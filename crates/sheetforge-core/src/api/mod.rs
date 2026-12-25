//! A JSON command API over a [`Document`]. The app's control port and the MCP server both run
//! commands through here, so an assistant can do anything a person can: draw, import, nest, set
//! up operations and post G-code. Lengths in parameters and results are in the drawing's display
//! units (inches by default) unless a command says otherwise.
//!
//! A command is one [`Command`] entry: its parameters (see [`args`]) and the function that does
//! it. The work itself is done by the same functions the app's buttons use (`edit`, `job`,
//! `check`, …); what's here only translates.

mod args;
mod cut;
mod draw;
mod make;
mod report;
mod sketch;

pub use args::{Kind, Param};
pub use report::{design_check, job_sheet_html, preview_svg};

use crate::doc::{Document, Id, Prim};
use crate::geom::BBox;
use crate::library::Library;
use crate::text::FontLib;
use args::{Args, flag, ids, param, text};
use serde_json::{Value, json};
use std::path::Path;

/// What a command can do to the drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Only looks at it.
    Reads,
    Edits,
    /// Puts another drawing in its place.
    Replaces,
}

pub struct Command {
    pub name: &'static str,
    pub about: &'static str,
    pub effect: Effect,
    params: &'static [Param],
    /// More parameters, depending on what the first one here is set to.
    by_choice: Option<(&'static str, &'static [(&'static str, &'static [Param])])>,
    run: fn(&mut Call) -> Result<Value, String>,
}

const fn cmd(name: &'static str, effect: Effect, about: &'static str, params: &'static [Param], run: fn(&mut Call) -> Result<Value, String>) -> Command {
    Command { name, about, effect, params, by_choice: None, run }
}

impl Command {
    const fn by_choice(mut self, key: &'static str, options: &'static [(&'static str, &'static [Param])]) -> Command {
        self.by_choice = Some((key, options));
        self
    }

    /// JSON schema of the parameters.
    pub fn schema(&self) -> Value {
        let mut s = args::schema(self.params);
        for (option, params) in self.by_choice.iter().flat_map(|(_, o)| *o) {
            let more = args::schema(params);
            for (k, v) in more["properties"].as_object().into_iter().flatten() {
                // Say which choice it goes with; the same name can mean something else in another.
                let v = with_option(v.clone(), option);
                match s["properties"].get(k) {
                    None => s["properties"][k] = v,
                    Some(old) => s["properties"][k] = merged(old.clone(), v),
                }
            }
        }
        s
    }

    /// Is this what the command takes? Says what's wrong with it if not.
    pub fn check(&self, p: &Value) -> Result<(), String> {
        let Some((key, options)) = self.by_choice else { return args::check(self.params, p) };
        // The deciding parameter first, then everything that goes with it.
        let decide: Vec<Param> = self.params.iter().filter(|x| x.name == key).copied().collect();
        args::check(&decide, &json!({ key: p.get(key) }))?;
        let what = p.get(key).and_then(Value::as_str).unwrap_or_default();
        let choice = match decide[0].kind {
            Kind::Choice(o) => Args::new(p, Default::default()).choice(key, o).unwrap_or(what),
            _ => what,
        };
        let more = options.iter().find(|(o, _)| *o == choice).map(|x| x.1).unwrap_or_default();
        args::check(&[self.params, more].concat(), p).map_err(|e| format!("{choice}: {e}"))
    }
}

fn with_option(mut v: Value, option: &str) -> Value {
    let about = v["description"].as_str().unwrap_or_default();
    v["description"] = json!(if about.is_empty() { format!("({option})") } else { format!("({option}) {about}") });
    v
}

/// One property used by two choices.
fn merged(a: Value, b: Value) -> Value {
    let about = format!("{} · {}", a["description"].as_str().unwrap_or_default(), b["description"].as_str().unwrap_or_default());
    let bare = |mut v: Value| {
        v.as_object_mut().map(|o| o.remove("description"));
        v
    };
    let (a, b) = (bare(a), bare(b));
    let mut kinds: Vec<Value> = match a.get("anyOf").and_then(Value::as_array) {
        Some(k) => k.clone(),
        None => vec![a],
    };
    if !kinds.contains(&b) {
        kinds.push(b);
    }
    let mut v = if kinds.len() == 1 { kinds.remove(0) } else { json!({"anyOf": kinds}) };
    v["description"] = json!(about);
    v
}

/// Every command that works on a drawing.
pub fn commands() -> impl Iterator<Item = &'static Command> {
    [cut::COMMANDS, draw::COMMANDS, make::COMMANDS, sketch::COMMANDS, report::COMMANDS].into_iter().flatten()
}

/// Commands that only make sense with the app's window open. The app does them itself; they're
/// listed here so their parameters are described and checked like the others.
pub static APP_COMMANDS: &[Command] = &[
    cmd("zoom_fit", Effect::Reads, "Zoom the app's view to fit the drawing.", &[], app_only),
    cmd("select", Effect::Reads, "Select shapes in the app.", &[ids("The shapes to select (an empty list selects nothing).").required()], app_only),
    cmd("get_selection", Effect::Reads, "Ids the user has selected in the app. Use this when they say \"this\" or \"the selected\".", &[], app_only),
    cmd("undo", Effect::Edits, "Undo the last change in the app.", &[], app_only),
    cmd("redo", Effect::Edits, "Redo in the app.", &[], app_only),
    cmd("simulate", Effect::Reads, "Start the cut simulation in the app.", &[flag("play", "false = show it paused."), args::num("t", "Seconds into the program to start at.").at_least(0.0)], app_only),
    cmd("show_gcode", Effect::Reads, "Post and open the G-code window in the app.", &[], app_only),
    cmd("open_file", Effect::Replaces, "Open a file in the app like File ▸ Open: a .sfg project, a DXF/SVG to import, an image (opens the trace window) or .nc/.tap/.gm G-code (preview).", &[text("path", "").required(), flag("ask", "Ask about unsaved work first, as when the user opens a file.")], app_only),
    cmd("view", Effect::Reads, "Show or hide things in the app's view.", &[flag("metal", "The finished parts, as metal."), flag("toolpath", ""), flag("rapids", "Moves between cuts."), flag("order", "Cut numbers."), flag("holes", "Ring every small hole with how it will be cut.")], app_only),
    cmd(
        "show_window",
        Effect::Reads,
        "Open or close one of the app's windows.",
        &[text("name", "script, nest, pattern, generator, machine, posts, cut_chart, tuning, array, offset, bridges, plate, corners, check, gcode or help.").required(), flag("open", "false = close it.")],
        app_only,
    ),
    cmd(
        "ui_input",
        Effect::Edits,
        "Drive the app's window like a person. Coordinates are window points as seen in screenshot.",
        &[param("events", Kind::Events, "{type:'click',x,y,button?,double?}, {type:'drag',x1,y1,x2,y2}, {type:'key',key:'R',ctrl?,shift?}, {type:'text',text}, {type:'move',x,y} or {type:'scroll',x,y,dy}, in order.").required()],
        app_only,
    ),
];

/// What the MCP server does itself, with or without the app.
pub static SERVER_COMMANDS: &[Command] = &[
    cmd("screenshot", Effect::Reads, "See the design: a picture of the app's window, or of the drawing and toolpath when the app isn't running.", &[args::int("width", "Pixels, without the app (default 1000).").at_least(200.0).at_most(3000.0)], app_only),
    cmd("app_status", Effect::Reads, "Is the SheetForge app running (live) or is this working without it (headless)? Also the open file and selection.", &[], app_only),
    cmd("launch_app", Effect::Reads, "Start the SheetForge app so the user can watch; later calls then act on its window. A drawing made without it moves into it.", &[text("open", "A file to open.")], app_only),
];

fn app_only(_: &mut Call) -> Result<Value, String> {
    Err("this needs the SheetForge app running: call launch_app first".into())
}

pub fn find(name: &str) -> Option<&'static Command> {
    commands().chain(APP_COMMANDS).find(|c| c.name == name)
}

/// Will this command draw or rebuild letters? Loading the fonts takes a moment, so the MCP
/// server only does it when needed.
pub fn needs_fonts(doc: &Document, method: &str, p: &Value) -> bool {
    let has_text = || doc.entities.iter().any(|e| matches!(e.prim, Some(Prim::Text(_))));
    match method {
        "run_script" | "make_sign" | "make_monogram" | "text_on_path" | "import_file" => true,
        "add_shape" => p.get("type").and_then(Value::as_str) == Some("text"),
        // Moving or copying text rebuilds its letters.
        "transform" | "nest" | "array" | "duplicate" | "open_project" => has_text(),
        _ => false,
    }
}

/// Run one command. All or nothing: a command that fails leaves the drawing exactly as it was
/// (no half-made operation, no stray layer).
pub fn execute(doc: &mut Document, lib: &mut Library, fonts: Option<&FontLib>, method: &str, p: &Value) -> Result<Value, String> {
    let c = find(method).ok_or_else(|| format!("unknown command '{method}'"))?;
    c.check(p).map_err(|e| format!("{method}: {e}"))?;
    let before = (c.effect != Effect::Reads).then(|| doc.clone());
    let a = Args::new(p, doc.units);
    let r = (c.run)(&mut Call { doc, lib, fonts, a });
    if r.is_err()
        && let Some(b) = before
    {
        *doc = b;
    }
    r
}

/// One command being run.
struct Call<'a> {
    doc: &'a mut Document,
    lib: &'a mut Library,
    fonts: Option<&'a FontLib>,
    a: Args<'a>,
}

impl<'a> Call<'a> {
    /// The shapes to work on: `ids`, or every shape when it's left out. Never none.
    fn ids(&self) -> Result<Vec<Id>, String> {
        let Some(ids) = self.a.ids() else {
            return if self.doc.entities.is_empty() { Err("there are no shapes in the drawing".into()) } else { Ok(self.doc.entities.iter().map(|e| e.id).collect()) };
        };
        if ids.is_empty() {
            return Err("ids is empty: name at least one shape".into());
        }
        let have: std::collections::HashSet<Id> = self.doc.entities.iter().map(|e| e.id).collect();
        match ids.iter().find(|i| !have.contains(i)) {
            Some(i) => Err(format!("there is no shape {i} (see list_shapes)")),
            None => Ok(ids),
        }
    }

    fn shape(&self, id: Id) -> Result<&crate::doc::Entity, String> {
        self.doc.entity(id).ok_or_else(|| format!("there is no shape {id} (see list_shapes)"))
    }

    /// The layer named in the call (made if it isn't there), or the usual one.
    fn layer(&mut self) -> Id {
        match self.a.text("layer") {
            Some(n) => self.doc.layer_named(n),
            None => self.doc.default_layer(),
        }
    }

    fn fonts(&self) -> Result<&'a FontLib, String> {
        self.fonts.ok_or_else(|| "the fonts aren't loaded yet: try again in a moment".into())
    }

    /// A length for the answer, in the drawing's units.
    fn out(&self, mm: f64) -> f64 {
        round(self.doc.units.from_mm(mm))
    }

    fn area(&self, mm2: f64) -> f64 {
        round(self.doc.units.from_mm(self.doc.units.from_mm(mm2)))
    }

    fn bbox(&self, b: &BBox) -> Value {
        if b.is_empty() {
            return Value::Null;
        }
        json!({"x": self.out(b.min.x), "y": self.out(b.min.y), "w": self.out(b.w()), "h": self.out(b.h())})
    }

    /// The usual answer for new shapes.
    fn made(&self, ids: &[Id]) -> Value {
        json!({"ids": ids, "count": ids.len(), "bbox": self.bbox(&self.doc.bbox_of(ids))})
    }
}

fn round(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

/// The one thing called `want`: by its exact name, or by part of it when only one fits.
fn by_name<'t, T>(list: &'t [T], name: impl Fn(&T) -> &str, want: &str, what: &str) -> Result<&'t T, String> {
    let w = want.trim().to_lowercase();
    if let Some(x) = list.iter().find(|x| name(x).to_lowercase() == w) {
        return Ok(x);
    }
    let fits: Vec<&T> = if w.is_empty() { vec![] } else { list.iter().filter(|x| name(x).to_lowercase().contains(&w)).collect() };
    match fits.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("no {what} is called \"{want}\". There are: {}", list.iter().map(|x| format!("\"{}\"", name(x))).collect::<Vec<_>>().join(", "))),
        many => Err(format!("\"{want}\" fits more than one {what}: {}. Give the whole name.", many.iter().map(|x| format!("\"{}\"", name(x))).collect::<Vec<_>>().join(", "))),
    }
}

/// Write a file the command produces, only as its own kind of file: a caller can't use it to
/// overwrite a script, a shell profile or a program (`~/.bashrc`, `*.exe`…). Links are refused
/// so the write can't be bounced somewhere else.
pub fn write_out(path: &Path, exts: &[&str], bytes: impl AsRef<[u8]>) -> Result<(), String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !exts.iter().any(|x| x.eq_ignore_ascii_case(&ext)) {
        return Err(format!("{}: this command only writes .{} files", path.display(), exts.join(" / .")));
    }
    if let Ok(m) = std::fs::symlink_metadata(path)
        && !m.file_type().is_file()
    {
        return Err(format!("{}: not a regular file (a link or folder); pick another name", path.display()));
    }
    // The check above is for a clear message; the write itself can't follow a link either,
    // even one swapped in after the check.
    crate::util::write_atomic(path, bytes.as_ref()).map_err(|e| format!("couldn't write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::Operation;
    use crate::geom::v2;

    fn run(doc: &mut Document, method: &str, p: Value) -> Result<Value, String> {
        execute(doc, &mut Library::builtin(), None, method, &p)
    }

    /// Every command: a name of its own, a schema with a description for the command, and each
    /// choice that decides about other parameters is a real one.
    #[test]
    fn the_command_table_is_sound() {
        let mut seen = std::collections::HashSet::new();
        for c in commands().chain(APP_COMMANDS).chain(SERVER_COMMANDS) {
            assert!(seen.insert(c.name), "{} is there twice", c.name);
            assert!(!c.about.is_empty(), "{}", c.name);
            let s = c.schema();
            assert_eq!(s["additionalProperties"], false, "{}", c.name);
            if let Some((key, options)) = c.by_choice {
                let k = c.params.iter().find(|p| p.name == key).unwrap_or_else(|| panic!("{}: no {key}", c.name));
                let Kind::Choice(all) = k.kind else { panic!("{}: {key} isn't a choice", c.name) };
                let first: Vec<&str> = all.iter().map(|o| o.split('|').next().unwrap()).collect();
                assert_eq!(first, options.iter().map(|o| o.0).collect::<Vec<_>>(), "{}", c.name);
            }
            // Something that isn't a parameter is refused everywhere.
            assert!(c.check(&json!({"no_such_thing": 1})).is_err(), "{}", c.name);
        }
    }

    #[test]
    fn problems_through_the_api() {
        let mut doc = Document::default();
        let layer = doc.layers[0].id;
        doc.add_entity(layer, vec![crate::Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0))], None);
        doc.add_entity(layer, vec![crate::Contour::rect(v2(60.0, 0.0), v2(60.01, 0.01))], None);
        let r = run(&mut doc, "find_problems", json!({})).unwrap();
        assert_eq!((r["count"].as_u64(), r["problems"][0]["kind"].as_str()), (Some(1), Some("Speck")), "{r}");
        assert_eq!(run(&mut doc, "fix_problems", json!({"kind": "loop"})).unwrap()["fixed"], 0);
        let r = run(&mut doc, "fix_problems", json!({})).unwrap();
        assert_eq!((r["fixed"].as_u64(), r["count"].as_u64(), doc.entities.len()), (Some(1), Some(0), 1), "{r}");
    }

    #[test]
    fn coincident_through_the_api_closes_the_outline() {
        use crate::sketch::Sketch;
        let mut doc = Document::default();
        let mut sk = Sketch::default();
        sk.add_line(v2(0.0, 0.0), v2(100.0, 0.0), 1e-6);
        sk.add_line(v2(100.0, 0.0), v2(50.0, 80.0), 1e-6);
        sk.add_line(v2(50.0, 81.0), v2(0.0, 0.0), 1e-6);
        let layer = doc.layers[0].id;
        let id = doc.add_entity(layer, sk.contours(), Some(Prim::Sketch(sk)));
        run(&mut doc, "sketch_constrain", json!({"id": id, "kind": "coincident", "a": 2, "b": 3})).unwrap();
        let e = doc.entity(id).unwrap();
        let Some(Prim::Sketch(sk)) = &e.prim else { panic!() };
        assert_eq!((sk.points.len(), sk.constraints.len()), (3, 0));
        assert!(e.contours.len() == 1 && e.contours[0].closed);
        // The two ends of one line can't become one.
        assert!(run(&mut doc, "sketch_constrain", json!({"id": id, "kind": "coincident", "a": 0, "b": 1})).is_err());
    }

    #[test]
    fn api_end_to_end() {
        let mut doc = Document { machine: crate::library::builtin_machines()[0].name.clone(), ..Default::default() };
        doc.operations.push(Operation::default());
        let r = run(&mut doc, "add_shape", json!({"type": "rect", "x": 1, "y": 1, "w": 6, "h": 4, "radius": 0.5})).unwrap();
        assert!(r["id"].as_u64().is_some());
        run(&mut doc, "add_shape", json!({"type": "circle", "x": 4, "y": 3, "d": 1})).unwrap();
        run(&mut doc, "generate_part", json!({"kind": "flange", "x": 8, "y": 1})).unwrap();
        let tp = run(&mut doc, "toolpath", json!({})).unwrap();
        assert_eq!(tp["holes"].as_u64().unwrap(), 8);
        let g = run(&mut doc, "post_gcode", json!({})).unwrap();
        assert!(g["head"].as_str().unwrap().starts_with("(v1.6-sc)"));
        let n = run(&mut doc, "nest", json!({})).unwrap();
        assert_eq!(n["unplaced"].as_u64().unwrap(), 0);
    }

    /// What list_operations says can be given back to set_operation as it is.
    #[test]
    fn an_operation_can_be_read_and_written_back() {
        let mut doc = Document::default();
        doc.operations.push(Operation { tabs: 3, common_line: true, ..Default::default() });
        doc.sheet.thickness = 3.0;
        let first = run(&mut doc, "list_operations", json!({})).unwrap()[0].clone();
        let before = doc.operations[0].clone();
        run(&mut doc, "set_operation", first.clone()).unwrap();
        assert_eq!(run(&mut doc, "list_operations", json!({})).unwrap()[0], first);
        let after = &doc.operations[0];
        assert_eq!((after.hole_rules.len(), after.side, after.order), (before.hole_rules.len(), before.side, before.order));
        for (a, b) in after.hole_rules.iter().zip(&before.hole_rules) {
            assert!((a.limit - b.limit).abs() < 1e-2 && a.action == b.action && a.unit == b.unit && a.circles_only == b.circles_only, "{a:?} {b:?}");
        }
    }

    #[test]
    fn names_that_fit_several_things_are_asked_about() {
        let mut doc = Document::default();
        doc.operations.push(Operation::default());
        let e = run(&mut doc, "set_operation", json!({"index": 0, "tool": "mild steel 16 ga"})).unwrap_err();
        assert!(e.contains("CUT60 · Mild steel 16 ga") && e.contains("45A · Mild steel 16 ga"), "{e}");
        run(&mut doc, "set_operation", json!({"index": 0, "tool": "cut60 · mild steel 14 ga"})).unwrap();
        assert_eq!(doc.operations[0].tool.name, "CUT60 · Mild steel 14 ga");
        assert!(run(&mut doc, "set_machine", json!({"name": "crossfire"})).unwrap_err().contains("more than one"));
        assert!(run(&mut doc, "delete", json!({"ids": [99]})).unwrap_err().contains("no shape 99"));
    }
}
