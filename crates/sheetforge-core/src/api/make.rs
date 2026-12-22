//! Making art and parts: files, pictures, generators, signs, scripts and saved parts.

use super::args::{Kind, Param, choice, flag, gap, ids, int, len, num, param, size, text};
use super::draw::{LAYER, align, style};
use super::{Call, Command, Effect::*, by_name, cmd, write_out};
use crate::doc::Prim;
use crate::edit;
use crate::generators::{self, PatternKind, PatternOpts};
use crate::geom::{Contour, Xform, v2};
use crate::import::{self, HalftoneOpts, Imported};
use crate::library::LibraryPart;
use crate::makers::{self, MonogramOpts, SignBorder, SignOpts, SignStyle, StackOpts};
use crate::raster::{self, RasterOpts, TraceMode, TraceQuality};
use crate::text::TextSpec;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PATH: Param = text("path", "Full path of the file.").required();
const FONT: Param = text("font", "");
const BOLD: Param = flag("bold", "");
const HOLE_D: Param = size("hole_d", "Hole diameter.");

const GENERATORS: &[&str] = &["Flange", "Gusset", "Bracket", "Gear", "Sprocket", "Sign", "Mandala", "Bolt circle", "Kerf test"];
const MODES: &[&str] = &["outline", "posterize|posterise", "centerline|centreline", "edges"];
const QUALITY: &[&str] = &["fast", "fine", "max"];
const PAPER: &[&str] = &["letter", "legal", "tabloid", "a4", "a3"];
const PATTERNS: &[&str] = &["circle", "hexagon|hex", "square", "diamond", "slot"];
const BORDERS: &[&str] = &["none", "plain", "rounded", "double"];

pub static COMMANDS: &[Command] = &[
    cmd("import_file", Edits, "Import a DXF or SVG file as one group.", &[PATH, flag("place", "true = beside what's already there (default), false = at the file's own coordinates.")], import_file),
    cmd(
        "trace_image",
        Edits,
        "Turn a PNG or JPG into cut paths.",
        &[
            PATH,
            choice("mode", MODES, "outline: dark shapes become closed cuts (default). posterize: a few tones, one layer each, for stacked art. centerline: line drawings become single open paths down the middle of each stroke, to etch or score. edges: edge lines of a photo."),
            choice("quality", QUALITY, "fine (default) smooths at 2×; max at 3× is slowest and smoothest."),
            int("threshold", "Darker than this is metal, 1-254 (default 128).").at_least(1.0).at_most(254.0),
            flag("adaptive", "For uneven light, such as photos of paper."),
            size("width", "Width of the traced art."),
            flag("fit_width", "false = width is that of the whole picture."),
            flag("invert", "Cut the light parts instead."),
            flag("main_only", "Keep only the biggest piece and its holes; best for photos of finished metal art."),
            gap("smooth", "How far the curves may stray from the pixels."),
            int("speckle", "Ignore blobs smaller than this many pixels."),
            int("levels", "Tones for posterize (default 3).").at_least(2.0).at_most(6.0),
            int("edge", "Edge sensitivity for edges mode (default 50).").at_most(100.0),
        ],
        trace_image,
    ),
    cmd(
        "straighten_image",
        Reads,
        "Flatten a phone photo of a drawing on paper taken at an angle, so it traces at true size. Writes a new PNG; then trace_image it with fit_width=false and width = the paper's width.",
        &[
            PATH,
            choice("paper", PAPER, "The paper's size (default letter), or give width and height."),
            size("width", "Paper width."),
            size("height", "Paper height."),
            param("corners", Kind::Pixels, "The paper's four corners in picture pixels; left out = found automatically."),
            text("out", "PNG to write (default: name-straightened.png beside the photo)."),
        ],
        straighten_image,
    ),
    cmd(
        "halftone_image",
        Edits,
        "Turn a photo into round holes, bigger where it's darker.",
        &[PATH, size("width", ""), size("pitch", "Between hole centres."), gap("min_d", "Smallest hole worth cutting."), size("max_d", "Largest hole."), gap("border", ""), flag("invert", ""), num("gamma", "Contrast, 1 = as it is.").above(0.0).at_most(10.0)],
        halftone_image,
    ),
    cmd(
        "generate_part",
        Edits,
        "Make a parametric part.",
        &[choice("kind", GENERATORS, "").required(), param("params", Kind::Numbers, "The generator's own settings by name; ask for them with list=true."), len("x", "Lower left corner; left out = beside what's there."), len("y", ""), LAYER, flag("list", "Only list the settings and their defaults.")],
        generate_part,
    ),
    cmd(
        "pattern_fill",
        Edits,
        "Fill a closed shape with a grid of holes: speaker grilles, lightening, decoration. Keeps clear of holes already in it.",
        &[param("id", Kind::Id, "The shape to fill.").required(), choice("kind", PATTERNS, "Default circle."), size("size", "Of each hole."), size("pitch", "Between hole centres."), gap("margin", "Metal left at the edge and round other holes."), flag("stagger", "Honeycomb rows (default true)."), num("angle", "Degrees.")],
        pattern_fill,
    ),
    cmd(
        "make_sign",
        Edits,
        "Make a sign ready to cut as one piece.",
        &[
            text("line1", "").required(),
            text("line2", ""),
            FONT,
            BOLD,
            size("size", "Capital letter height of line 1."),
            num("line2_scale", "Size of line 2 against line 1.").at_least(0.15).at_most(1.0),
            choice("style", &["cutout", "connected"], "cutout: letters cut out of a plate, with bridges. connected: the letters are the sign, joined by rails."),
            choice("border", BORDERS, ""),
            gap("margin", "Between the letters and the edge."),
            size("web", "Width of frame, rails and bridges."),
            int("holes", "Mounting holes: 0, 2 or 4.").at_most(4.0),
            HOLE_D,
            flag("top_rail", "connected: a rail along the top too."),
        ],
        make_sign,
    ),
    cmd(
        "make_monogram",
        Edits,
        "Make a monogram in one piece: a big initial in a ring, with a name cut into a banner.",
        &[
            text("initial", "").required(),
            text("name", ""),
            text("subtitle", "A smaller line, like EST. 2024."),
            FONT,
            text("initial_font", ""),
            BOLD,
            size("diameter", ""),
            flag("ring", ""),
            size("ring_w", "Ring width."),
            size("name_size", "Capital letter height of the name."),
            int("holes", "Hanging holes: 0, 1 or 2.").at_most(2.0),
            HOLE_D,
        ],
        make_monogram,
    ),
    cmd(
        "make_stack",
        Edits,
        "Turn art into stacked layers: the art on top, solid layers under it that each stand out further, and spacer bolt holes through all of them. Each goes on its own layer (Stack 1 (top), Stack 2 …). Returns ids per layer.",
        &[
            ids("The art; left out = every shape."),
            int("layers", "2 or 3.").at_least(2.0).at_most(3.0),
            size("margin", "How far each layer stands out past the one above."),
            int("holes", "").at_most(50.0),
            HOLE_D,
            gap("web", "Metal round a hole."),
            gap("gap", "Between the layers on the sheet."),
        ],
        make_stack,
    ),
    cmd(
        "text_on_path",
        Edits,
        "Put text along a shape: a line, arc, circle, spline or any outline. On a closed shape it stands outside, centred on top.",
        &[
            param("id", Kind::Id, "The shape to follow.").required(),
            text("text", "").required(),
            FONT,
            BOLD,
            size("size", "Capital letter height (default 1 inch)."),
            len("offset", "Away from the curve."),
            choice("align", &["left", "center|centre", "right"], "Default center."),
            flag("flip", "The other side: inside a closed shape, along the bottom."),
            len("start", "Extra distance along the curve."),
            LAYER,
        ],
        text_on_path,
    ),
    cmd(
        "run_script",
        Edits,
        "Run a Rhai script that draws shapes (drawing units): circle(x,y,d) rect(x,y,w,h) rrect(x,y,w,h,r) line(x1,y1,x2,y2) polygon(x,y,r,n) star(x,y,r,n,ratio) slot(x1,y1,x2,y2,w) ellipse(x,y,rx,ry) arc(x,y,r,start_deg,sweep_deg) poly([[x,y],..],closed) text(s,x,y,size) text_arc(s,cx,cy,size,r); maths: sin cos sqrt abs pow rad deg rand() seed(n). Loops and variables are normal Rhai. The result is one group.",
        &[text("code", "").required(), LAYER],
        run_script,
    ),
    cmd("list_parts", Reads, "List the user's saved parts (name, size).", &[], list_parts),
    cmd("insert_part", Edits, "Put a saved part on the drawing.", &[text("name", "").required(), len("x", "Lower left corner; left out = beside what's there."), len("y", ""), LAYER], insert_part),
    cmd("save_part", Reads, "Save shapes to the user's parts, to use in other drawings. A part of the same name is replaced.", &[ids("Which shapes.").required(), text("name", "").required()], save_part),
];

fn set<T>(field: &mut T, v: Option<T>) {
    if let Some(v) = v {
        *field = v;
    }
}

fn import_file(c: &mut Call) -> Result<Value, String> {
    let path = Path::new(c.a.text("path").unwrap_or_default());
    let imp = import::import_file(path, c.doc.units, c.fonts)?;
    let warnings = imp.warnings.clone();
    let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ids = edit::add_imported(c.doc, imp, &name, c.a.flag("place").unwrap_or(true));
    let mut r = c.made(&ids);
    r["warnings"] = json!(warnings);
    Ok(r)
}

fn trace_image(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let img = import::load_image(Path::new(a.text("path").unwrap_or_default()))?;
    let mut o = RasterOpts::default();
    set(
        &mut o.mode,
        a.choice("mode", MODES).map(|m| match m {
            "posterize" => TraceMode::Posterize,
            "centerline" => TraceMode::Centerline,
            "edges" => TraceMode::Edges,
            _ => TraceMode::Outline,
        }),
    );
    set(
        &mut o.quality,
        a.choice("quality", QUALITY).map(|q| match q {
            "fast" => TraceQuality::Fast,
            "max" => TraceQuality::Max,
            _ => TraceQuality::Fine,
        }),
    );
    set(&mut o.threshold, a.int("threshold").map(|t| t as u8));
    set(&mut o.width_mm, a.len("width"));
    set(&mut o.invert, a.flag("invert"));
    set(&mut o.adaptive, a.flag("adaptive"));
    set(&mut o.main_only, a.flag("main_only"));
    set(&mut o.fit_width, a.flag("fit_width"));
    set(&mut o.speckle, a.int("speckle"));
    set(&mut o.smooth, a.len("smooth"));
    set(&mut o.levels, a.int("levels"));
    set(&mut o.edge, a.int("edge").map(|e| e as u8));
    let t = web_time::Instant::now();
    let imp = raster::trace(&img, &o)?;
    let warnings = imp.warnings.clone();
    let ids = edit::add_imported(c.doc, imp, "Trace", true);
    let mut r = c.made(&ids);
    r["open_paths"] = json!(ids.iter().filter_map(|i| c.doc.entity(*i)).flat_map(|e| &e.contours).filter(|c| !c.closed).count());
    r["seconds"] = json!((t.elapsed().as_secs_f64() * 100.0).round() / 100.0);
    r["warnings"] = json!(warnings);
    Ok(r)
}

fn straighten_image(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let path = Path::new(a.text("path").unwrap_or_default());
    let img = import::load_image(path)?;
    let corners = match a.pixels("corners") {
        Some(p) => raster::order_corners(&p).ok_or("corners: four [x, y] points in picture pixels")?,
        None => raster::find_paper(&img).ok_or("couldn't find a sheet of paper in the photo: pass corners")?,
    };
    let paper = a.choice("paper", PAPER);
    let paper_mm = match (paper, a.len("width"), a.len("height")) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) => return Err("give either paper, or width and height".into()),
        (Some("legal"), ..) => (215.9, 355.6),
        (Some("tabloid"), ..) => (279.4, 431.8),
        (Some("a4"), ..) => (210.0, 297.0),
        (Some("a3"), ..) => (297.0, 420.0),
        (None, Some(w), Some(h)) => (w, h),
        (None, Some(_), None) | (None, None, Some(_)) => return Err("give both width and height".into()),
        _ => (215.9, 279.4),
    };
    let (pw, ph) = if a.has("width") {
        paper_mm
    } else {
        // Standard paper turns to match how it lies in the photo.
        raster::orient_paper(&corners, img.width(), img.height(), paper_mm)
    };
    let (ow, oh) = raster::straightened_size(&corners, (pw, ph));
    let flat = raster::warp_perspective(&img, corners, ow, oh)?;
    let out = match a.text("out") {
        Some(o) => PathBuf::from(o),
        None => path.with_file_name(format!("{}-straightened.png", path.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default())),
    };
    let mut png = std::io::Cursor::new(Vec::new());
    flat.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    write_out(&out, &["png"], png.into_inner())?;
    let aspect = raster::estimate_aspect(&corners, img.width(), img.height());
    Ok(json!({
        "out": out.display().to_string(), "pixels": [ow, oh], "paper": [c.out(pw), c.out(ph)],
        "corners": corners.iter().map(|c| [c.x.round(), c.y.round()]).collect::<Vec<_>>(),
        "measured_aspect": (aspect * 1000.0).round() / 1000.0,
        "next": "trace_image with fit_width=false and width = paper width"
    }))
}

fn halftone_image(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let img = import::load_image(Path::new(a.text("path").unwrap_or_default()))?;
    let mut o = HalftoneOpts::default();
    set(&mut o.width_mm, a.len("width"));
    set(&mut o.pitch, a.len("pitch"));
    set(&mut o.min_d, a.len("min_d"));
    set(&mut o.max_d, a.len("max_d"));
    set(&mut o.border, a.len("border"));
    set(&mut o.gamma, a.num("gamma"));
    set(&mut o.invert, a.flag("invert"));
    let ids = edit::add_imported(c.doc, import::halftone(&img, &o), "Halftone", true);
    Ok(c.made(&ids))
}

fn generate_part(c: &mut Call) -> Result<Value, String> {
    let kind = c.a.choice("kind", GENERATORS).unwrap_or_default();
    let mut params = generators::defaults(kind);
    let u = c.doc.units;
    if c.a.on("list") {
        let list: Vec<Value> = params.0.iter().map(|(k, v)| json!({"name": k, "default": if generators::is_length(k) { c.out(*v) } else { *v }})).collect();
        return Ok(json!({"params": list}));
    }
    for (k, v) in c.a.numbers("params") {
        if !params.0.iter().any(|(n, _)| n == k) {
            return Err(format!("{kind} has no setting \"{k}\". It has: {}", params.0.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")));
        }
        params.set(k, if generators::is_length(k) { u.to_mm(v) } else { v });
    }
    let cs = match (c.a.len("x"), c.a.len("y")) {
        (None, None) => edit::placed_beside(c.doc, generators::generate(kind, &params, v2(0.0, 0.0))),
        (x, y) => generators::generate(kind, &params, v2(x.unwrap_or(0.0), y.unwrap_or(0.0))),
    };
    if cs.is_empty() {
        return Err(format!("those settings don't make a {kind}"));
    }
    let layer = c.layer();
    let ids = edit::add_grouped(c.doc, layer, kind, cs);
    let mut r = c.made(&ids);
    r["notes"] = json!(generators::param_notes(kind, &params, u));
    Ok(r)
}

fn pattern_fill(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let mut o = PatternOpts::default();
    set(
        &mut o.kind,
        a.choice("kind", PATTERNS).map(|k| match k {
            "hexagon" => PatternKind::Hexagon,
            "square" => PatternKind::Square,
            "diamond" => PatternKind::Diamond,
            "slot" => PatternKind::Slot,
            _ => PatternKind::Circle,
        }),
    );
    set(&mut o.size, a.len("size"));
    set(&mut o.pitch, a.len("pitch"));
    set(&mut o.margin, a.len("margin"));
    set(&mut o.stagger, a.flag("stagger"));
    set(&mut o.angle, a.num("angle"));
    let id = a.id("id").unwrap_or_default();
    c.shape(id)?;
    let (new, holes) = edit::pattern_fill(c.doc, id, &o)?;
    Ok(json!({"id": new, "holes": holes}))
}

fn add_made(c: &mut Call, m: makers::Made, name: &str) -> Value {
    let imp = Imported { layers: vec![("Cut".into(), m.contours)], ..Default::default() };
    let ids = edit::add_imported(c.doc, imp, name, true);
    let mut r = c.made(&ids);
    r["notes"] = json!(m.notes);
    r
}

fn make_sign(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let text = |k: &str| a.text(k).map(String::from);
    let mut o = SignOpts { line1: text("line1").unwrap_or_default(), line2: text("line2").unwrap_or_default(), ..Default::default() };
    set(&mut o.family, text("font"));
    set(&mut o.bold, a.flag("bold"));
    set(&mut o.size, a.len("size"));
    set(&mut o.line2_scale, a.num("line2_scale"));
    set(&mut o.style, a.choice("style", &["cutout", "connected"]).map(|s| if s == "connected" { SignStyle::Connected } else { SignStyle::CutOut }));
    set(
        &mut o.border,
        a.choice("border", BORDERS).map(|b| match b {
            "none" => SignBorder::None,
            "plain" => SignBorder::Plain,
            "double" => SignBorder::Double,
            _ => SignBorder::Rounded,
        }),
    );
    set(&mut o.margin, a.len("margin"));
    set(&mut o.web, a.len("web"));
    set(&mut o.holes, a.int("holes"));
    set(&mut o.hole_d, a.len("hole_d"));
    set(&mut o.top_rail, a.flag("top_rail"));
    let made = makers::make_sign(c.fonts()?, &o)?;
    Ok(add_made(c, made, "Sign"))
}

fn make_monogram(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let text = |k: &str| a.text(k).map(String::from);
    let mut o = MonogramOpts { initial: text("initial").unwrap_or_default(), name: text("name").unwrap_or_default(), subtitle: text("subtitle").unwrap_or_default(), ..Default::default() };
    set(&mut o.family, text("font"));
    set(&mut o.initial_family, text("initial_font"));
    set(&mut o.bold, a.flag("bold"));
    set(&mut o.diameter, a.len("diameter"));
    set(&mut o.ring, a.flag("ring"));
    set(&mut o.ring_w, a.len("ring_w"));
    set(&mut o.name_size, a.len("name_size"));
    set(&mut o.holes, a.int("holes"));
    set(&mut o.hole_d, a.len("hole_d"));
    let made = makers::make_monogram(c.fonts()?, &o)?;
    Ok(add_made(c, made, "Monogram"))
}

fn make_stack(c: &mut Call) -> Result<Value, String> {
    let ids = c.ids()?;
    let a = c.a;
    let art: Vec<Contour> = c.doc.picked(&ids).iter().flat_map(|e| e.contours.clone()).collect();
    let mut o = StackOpts::default();
    set(&mut o.layers, a.int("layers"));
    set(&mut o.margin, a.len("margin"));
    set(&mut o.holes, a.int("holes"));
    set(&mut o.hole_d, a.len("hole_d"));
    set(&mut o.web, a.len("web"));
    set(&mut o.gap, a.len("gap"));
    let st = makers::make_stack(&art, &o)?;
    let layers = edit::place_stack(c.doc, &ids, st.layers, o.gap);
    Ok(json!({"layers": layers, "holes": st.holes.len(), "notes": st.notes}))
}

fn text_on_path(c: &mut Call) -> Result<Value, String> {
    let a = c.a;
    let e = c.shape(a.id("id").unwrap_or_default())?;
    let curve = e.contours.iter().max_by(|a, b| a.length().total_cmp(&b.length())).cloned().ok_or("that shape has no outline")?;
    let mut t = TextSpec {
        text: a.text("text").unwrap_or_default().into(),
        size: a.len("size").unwrap_or(25.4),
        path: Some(curve),
        path_offset: a.len("offset").unwrap_or(0.0),
        path_flip: a.on("flip"),
        path_start: a.len("start").unwrap_or(0.0),
        align: align(c).unwrap_or(crate::text::Align::Center),
        ..Default::default()
    };
    style(c, &mut t);
    let cs = c.fonts()?.layout(&t);
    if cs.is_empty() {
        return Err("no font could draw that text".into());
    }
    let layer = c.layer();
    let id = c.doc.add_entity(layer, cs, Some(Prim::Text(t)));
    Ok(json!({"id": id, "bbox": c.bbox(&c.doc.bbox_of(&[id]))}))
}

fn run_script(c: &mut Call) -> Result<Value, String> {
    let out = crate::script::run(c.a.text("code").unwrap_or_default(), c.doc.units, c.fonts)?;
    let layer = c.layer();
    let ids = if out.contours.is_empty() { vec![] } else { edit::add_grouped(c.doc, layer, "Script", out.contours) };
    let mut r = c.made(&ids);
    r["log"] = json!(out.log);
    Ok(r)
}

fn list_parts(c: &mut Call) -> Result<Value, String> {
    Ok(c.lib.parts.iter().map(|p| json!({"name": p.name, "w": c.out(p.size().x), "h": c.out(p.size().y), "loops": p.contours.len()})).collect())
}

fn insert_part(c: &mut Call) -> Result<Value, String> {
    let part = by_name(&c.lib.parts, |p| &p.name, c.a.text("name").unwrap_or_default(), "saved part")?.clone();
    let cs = if c.a.has("x") || c.a.has("y") {
        let xf = Xform::translate(c.a.xy("x", "y"));
        part.contours.iter().map(|c| c.transformed(&xf)).collect()
    } else {
        edit::placed_beside(c.doc, part.contours)
    };
    let layer = c.layer();
    let ids = edit::add_grouped(c.doc, layer, &part.name, cs);
    Ok(c.made(&ids))
}

fn save_part(c: &mut Call) -> Result<Value, String> {
    let part = LibraryPart::from_entities(c.a.text("name").unwrap_or_default().trim(), &c.doc.picked(&c.ids()?));
    Ok(json!({"saved": c.lib.save_part(&part)?}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_generator_can_be_asked_for() {
        assert_eq!(super::GENERATORS, crate::generators::generator_names());
    }
}
