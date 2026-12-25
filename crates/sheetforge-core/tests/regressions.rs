//! Bugs that were found by reading the code, each pinned by a test.

use serde_json::{Value, json};
use sheetforge_core::api;
use sheetforge_core::cam::{self, Operation};
use sheetforge_core::check::{Level, job_check};
use sheetforge_core::geom::{Contour, v2};
use sheetforge_core::library::Library;
use sheetforge_core::region::net_area;
use sheetforge_core::{Document, Id};

struct Rig {
    doc: Document,
    lib: Library,
}

impl Rig {
    fn new() -> Rig {
        let lib = Library::builtin();
        let doc = Document { machine: lib.machines[0].name.clone(), operations: vec![Operation::default()], ..Default::default() };
        Rig { doc, lib }
    }
    fn try_run(&mut self, method: &str, p: Value) -> Result<Value, String> {
        api::execute(&mut self.doc, &mut self.lib, None, method, &p)
    }
    fn run(&mut self, method: &str, p: Value) -> Value {
        self.try_run(method, p.clone()).unwrap_or_else(|e| panic!("{method} {p}: {e}"))
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) -> Id {
        self.run("add_shape", json!({"type": "rect", "x": x, "y": y, "w": w, "h": h}))["id"].as_u64().unwrap()
    }
    /// Metal area of the whole drawing, in square inches.
    fn area(&self) -> f64 {
        let cs: Vec<&Contour> = self.doc.entities.iter().flat_map(|e| e.contours.iter()).collect();
        net_area(&cs) / 25.4 / 25.4
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3 * b.abs().max(1.0)
}

// ------------------------------------------------------------------ G-code safety

#[test]
fn a_part_on_the_sheet_corner_is_reported_when_its_leads_leave_the_table() {
    let mut r = Rig::new();
    r.rect(0.0, 0.0, 4.0, 4.0);
    let tp = cam::generate(&r.doc);
    let lowest = tp.cuts.iter().flat_map(|c| c.segs()).map(|s| s.bbox().min).fold(0.0f64, |m, p| m.min(p.x).min(p.y));
    assert!(lowest < -0.5, "the path really does go past zero: {lowest}");
    let f = job_check(&r.doc, &tp, &r.lib);
    assert!(f.iter().any(|f| f.level >= Level::Warn), "nothing said about it: {f:?}");
}

#[test]
fn a_missing_post_is_never_swapped_for_another() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 4.0, 4.0);
    r.lib.machines[0].post = "My deleted post".into();
    let e = r.try_run("post_gcode", json!({})).expect_err("posted with some other machine's dialect");
    assert!(e.contains("My deleted post"), "{e}");
}

#[test]
fn a_missing_machine_is_never_swapped_for_another() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 4.0, 4.0);
    r.doc.machine = "Somebody else's table".into();
    let e = r.try_run("post_gcode", json!({})).expect_err("posted for some other machine");
    assert!(e.contains("Somebody else's table"), "{e}");
}

#[test]
fn a_typo_in_a_post_template_is_an_error_not_a_blank() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 4.0, 4.0);
    r.lib.posts[0].pierce = r.lib.posts[0].pierce.replace("{pierce_height}", "{peirce_height}");
    let e = r.try_run("post_gcode", json!({})).expect_err("posted G0 Z with no number");
    assert!(e.contains("peirce_height"), "{e}");
}

#[test]
fn removing_every_hole_group_means_no_special_treatment() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 6.0, 6.0);
    r.run("add_shape", json!({"type": "circle", "x": 4, "y": 4, "d": 1.0}));
    r.doc.operations[0].hole_rules.clear();
    let tp = cam::generate(&r.doc);
    let hole = tp.cuts.iter().find(|c| c.kind == cam::CutKind::Hole).unwrap();
    assert_eq!(hole.feed, r.doc.operations[0].tool.feed, "a hidden setting slowed the hole down");
}

#[test]
fn the_twin_lowers_the_torch_when_the_controller_does_the_z_moves() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 4.0, 4.0);
    r.doc.machine = r.lib.machines.iter().find(|m| m.post.contains("QtPlasmaC")).unwrap().name.clone();
    let t = r.run("twin_check", json!({}));
    let cut = &t[0]["cut_height"];
    let want = r.doc.operations[0].tool.cut_height / 25.4;
    assert!((cut[0].as_f64().unwrap() - want).abs() < 0.01, "cut height seen {cut}, chart says {want}");
}

#[test]
fn a_hole_that_gets_a_drill_mark_is_not_said_to_vanish() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 6.0, 6.0);
    r.run("add_shape", json!({"type": "circle", "x": 4, "y": 4, "d": 0.03}));
    let said = r.run("design_check", json!({})).to_string();
    assert!(said.contains("special cut") && !said.contains("vanish"), "{said}");
}

#[test]
fn a_turned_rectangle_keeps_a_positive_size() {
    let mut r = Rig::new();
    let id = r.rect(1.0, 1.0, 6.0, 2.0);
    r.run("transform", json!({"ids": [id], "rotate": 90}));
    let Some(sheetforge_core::doc::Prim::Rect { a, b, .. }) = r.doc.entity(id).unwrap().prim else { panic!("not a rectangle any more") };
    assert!((b.x - a.x - 2.0 * 25.4).abs() < 1e-6 && (b.y - a.y - 6.0 * 25.4).abs() < 1e-6, "{a:?} {b:?}");
}

/// One detail with a special cut mustn't hide a real problem in the same imported shape.
#[test]
fn a_part_too_small_to_cut_is_still_a_warning() {
    let mut r = Rig::new();
    r.rect(1.0, 1.0, 6.0, 6.0);
    r.run("add_shape", json!({"type": "rect", "x": 10, "y": 10, "w": 0.03, "h": 0.03}));
    assert!(r.run("design_check", json!({})).to_string().contains("vanish"));
}

#[test]
fn a_dxf_has_each_layer_once() {
    let mut d = sheetforge_core::Document::default();
    let zero = d.layer_named("0");
    d.add_entity(zero, vec![Contour::circle(v2(5.0, 5.0), 2.0)], None);
    let dxf = String::from_utf8(sheetforge_core::export::export_dxf(&d, sheetforge_core::doc::Units::Mm).unwrap()).unwrap();
    let lines: Vec<&str> = dxf.lines().map(str::trim).collect();
    let tables = lines.windows(12).filter(|w| w[0] == "LAYER" && w[1] != "2" && w.windows(2).any(|x| x == ["2", "0"])).count();
    assert_eq!(tables, 1);
}

// ------------------------------------------------------------------ booleans

#[test]
fn union_of_three_overlapping_shapes_is_one_outline() {
    let mut r = Rig::new();
    // Two squares apart, and a bar across both.
    let ids = [r.rect(0.0, 0.0, 2.0, 2.0), r.rect(4.0, 0.0, 2.0, 2.0), r.rect(1.0, 0.5, 4.0, 1.0)];
    r.run("boolean", json!({"ids": ids, "op": "union"}));
    let n: usize = r.doc.entities.iter().map(|e| e.contours.len()).sum();
    assert_eq!(n, 1, "one outline");
    assert!(near(r.area(), 4.0 + 4.0 + 2.0), "{}", r.area());
}

#[test]
fn union_keeps_the_holes_of_a_plate() {
    let mut r = Rig::new();
    let plate = r.rect(0.0, 0.0, 4.0, 4.0);
    r.doc.entity_mut(plate).unwrap().contours.push(Contour::circle(v2(50.8, 50.8), 12.7));
    let tab = r.rect(3.5, 1.0, 2.0, 1.0);
    r.run("boolean", json!({"ids": [plate, tab], "op": "union"}));
    let hole = std::f64::consts::PI * 0.25;
    assert!(near(r.area(), 16.0 + 1.5 - hole), "{}", r.area());
}

#[test]
fn subtracting_two_overlapping_circles_leaves_one_opening() {
    let mut r = Rig::new();
    let plate = r.rect(0.0, 0.0, 6.0, 6.0);
    let a = r.run("add_shape", json!({"type": "circle", "x": 2.5, "y": 3, "d": 2}))["id"].as_u64().unwrap();
    let b = r.run("add_shape", json!({"type": "circle", "x": 3.5, "y": 3, "d": 2}))["id"].as_u64().unwrap();
    r.run("boolean", json!({"ids": [plate, a, b], "op": "subtract"}));
    let cs: usize = r.doc.entities.iter().map(|e| e.contours.len()).sum();
    assert_eq!(cs, 2, "the plate and one opening");
    // Two unit circles one apart overlap by 2·acos(1/2) − √3/2.
    let lens = 2.0 * (0.5f64).acos() - 3f64.sqrt() / 2.0;
    assert!(near(r.area(), 36.0 - (2.0 * std::f64::consts::PI - lens)), "{}", r.area());
    // The arcs survive: this isn't a many-sided polygon.
    let verts: usize = r.doc.entities.iter().flat_map(|e| &e.contours).map(|c| c.verts.len()).sum();
    assert!(verts <= 16, "{verts} vertices");
}

#[test]
fn a_boolean_that_leaves_nothing_changes_nothing() {
    let mut r = Rig::new();
    let small = r.rect(1.0, 1.0, 1.0, 1.0);
    let big = r.rect(0.0, 0.0, 4.0, 4.0);
    assert!(r.try_run("boolean", json!({"ids": [small, big], "op": "subtract"})).is_err());
    assert_eq!(r.doc.entities.len(), 2);
}

// ------------------------------------------------------------------ nothing lost

#[test]
fn an_etched_copy_of_an_outline_is_not_a_duplicate() {
    let mut r = Rig::new();
    let a = r.rect(1.0, 1.0, 4.0, 4.0);
    let etch = r.doc.layer_named("Etch");
    let b = r.rect(1.0, 1.0, 4.0, 4.0);
    r.doc.entity_mut(b).unwrap().layer = etch;
    r.run("remove_duplicates", json!({}));
    assert!(r.doc.entity(a).is_some() && r.doc.entity(b).is_some(), "the etch line was deleted");
}

#[test]
fn joining_keeps_shapes_in_their_group() {
    let mut r = Rig::new();
    let g = r.doc.add_group("Bracket");
    let mut ids = vec![];
    for (x1, y1, x2, y2) in [(0, 0, 4, 0), (4, 0, 4, 4), (4, 4, 0, 0)] {
        let id = r.run("add_shape", json!({"type": "line", "x1": x1, "y1": y1, "x2": x2, "y2": y2}))["id"].as_u64().unwrap();
        r.doc.entity_mut(id).unwrap().group = Some(g);
        ids.push(id);
    }
    r.run("join", json!({"ids": ids}));
    assert_eq!(r.doc.entities.len(), 1);
    assert_eq!(r.doc.entities[0].group, Some(g));
}

// ------------------------------------------------------------------ the command API says no

#[test]
fn misspelt_or_impossible_parameters_are_refused() {
    let mut r = Rig::new();
    let id = r.rect(1.0, 1.0, 4.0, 4.0);
    for (method, p) in [
        ("set_operation", json!({"index": 0, "side": "outisde"})),
        ("set_operation", json!({"index": 0, "lead_in": "spiral"})),
        ("set_operation", json!({"index": 0, "order": "random"})),
        ("set_operation", json!({"index": 0, "cut_hieght": 0.06})),
        ("set_operation", json!({"index": 0, "kerf": "0.05"})),
        ("transform", json!({"ids": [id], "rotation": 45})),
        ("transform", json!({"ids": [id], "mirror": "horizontal"})),
        ("add_shape", json!({"type": "rect", "x": 0, "y": 0, "w": 0, "h": 2})),
        ("add_shape", json!({"type": "circle", "x": 0, "y": 0, "d": -1})),
        ("nest", json!({"gravity": "up"})),
        ("pattern_fill", json!({"id": id, "kind": "triangle"})),
    ] {
        let before = r.doc.clone();
        assert!(r.try_run(method, p.clone()).is_err(), "{method} {p} was accepted");
        assert!(r.doc == before, "{method} {p} changed the drawing");
    }
}

#[test]
fn every_documented_parameter_is_in_the_schema() {
    let c = api::commands().find(|c| c.name == "set_operation").unwrap();
    let schema = c.schema();
    for k in ["pierce_height", "cut_height", "pierce_delay", "thc", "ihs", "lead_in", "lead_out", "tabs", "hole_rules", "layers", "order"] {
        assert!(schema["properties"].get(k).is_some(), "set_operation's schema doesn't mention {k}");
    }
}

#[test]
fn test_cuts_are_their_own_job_and_leave_the_drawing_alone() {
    let mut r = Rig::new();
    let before = r.doc.clone();
    let v = r.run("test_cuts", json!({"test": "speed", "from": 100, "to": 140, "lines": 5}));
    assert_eq!(v["lines"], json!(["100 ipm", "110 ipm", "120 ipm", "130 ipm", "140 ipm"]));
    assert_eq!(v["stops_before_each_line"], json!(false));
    // Two values that are the same, and a test there isn't.
    assert!(r.try_run("test_cuts", json!({"test": "speed", "from": 100, "to": 100})).is_err());
    assert!(r.try_run("test_cuts", json!({"test": "amps"})).is_err());
    r.run("set_machine", json!({"name": "Torchmate 4400"}));
    let v = r.run("test_cuts", json!({"test": "pierce_delay"}));
    assert_eq!(v["stops_before_each_line"], json!(true));
    r.doc.machine = before.machine.clone();
    assert_eq!(r.doc, before);
}
