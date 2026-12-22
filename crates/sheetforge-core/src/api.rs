//! A JSON command API over a [`Document`]. The GUI's control port and the MCP server both run
//! commands through here, so an agent can do anything a person can: draw, import, nest, set up
//! operations and post G-code. Lengths in params/results are in the document's display units
//! (inches by default) unless a command says otherwise.

use crate::cam::{self, CutSide, LeadKind, Operation};
use crate::doc::{Document, Id, Prim, Units};
use crate::geom::{BBox, BoolOp, Contour, V2, Xform, v2};
use crate::library::Machine;
use crate::post::Post;
use crate::text::{FontLib, TextSpec};
use serde_json::{Value, json};

pub struct ApiCtx<'a> {
    pub fonts: Option<&'a FontLib>,
    /// Folder holding the user's library (parts/). None = no library access.
    pub config_dir: Option<std::path::PathBuf>,
    pub machines: &'a [Machine],
    pub posts: &'a [Post],
    pub tools: &'a [cam::Tool],
}

pub struct CommandInfo {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON schema for params.
    pub schema: fn() -> Value,
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": props, "required": required})
}

/// G-code file types a post may write: the post's own extension and the usual ones.
fn gcode_exts(post_ext: &str) -> Vec<&str> {
    let mut v = vec!["nc", "tap", "ngc", "gcode", "cnc"];
    if !post_ext.is_empty() && !v.iter().any(|x| x.eq_ignore_ascii_case(post_ext)) {
        v.push(post_ext);
    }
    v
}

/// Write a file the command produces, only as its own kind of file: a caller can't use it to
/// overwrite a script, a shell profile or a program (`~/.bashrc`, `*.exe`…). Links are refused
/// so the write can't be bounced somewhere else.
pub fn write_out(path: &std::path::Path, exts: &[&str], bytes: impl AsRef<[u8]>) -> Result<(), String> {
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

pub fn commands() -> Vec<CommandInfo> {
    vec![
        CommandInfo { name: "summary", description: "Document overview: units, sheet, machine, layers, shape count, operations, toolpath stats.", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "list_shapes", description: "List shapes with id, layer, kind, bounding box (doc units), closed/open counts.", schema: || obj(json!({"limit": {"type": "integer"}}), &[]) },
        CommandInfo { name: "new_document", description: "Start a new empty document (keeps machine and units).", schema: || obj(json!({}), &[]) },
        CommandInfo {
            name: "set_sheet",
            description: "Set sheet size/material/thickness, display units ('inch' or 'mm') and how many sheets the job has (laid out side by side; each gets its own G-code file). full_sheet=true drops a remnant outline.",
            schema: || obj(json!({"width": {"type": "number"}, "height": {"type": "number"}, "material": {"type": "string"}, "thickness": {"type": "number"}, "units": {"type": "string", "enum": ["inch", "mm"]}, "sheets": {"type": "integer"}, "full_sheet": {"type": "boolean"}}), &[]),
        },
        CommandInfo {
            name: "add_shape",
            description: "Draw a shape. type: rect{x,y,w,h,radius?} | circle{x,y,d} | line{x1,y1,x2,y2} | polygon{x,y,r,sides,rotation?} | star{x,y,r,inner_ratio?,points?} | slot{x1,y1,x2,y2,width} | ellipse{x,y,rx,ry} | arc{x,y,r,start,sweep} (degrees) | polyline{points:[[x,y],..],closed} | text{text,x,y,size(cap height),font?,bold?,align?,arc_radius? (bend around a circle centred at x,y; negative = under)}. Coordinates in doc units. Returns the new id.",
            schema: || obj(json!({"type": {"type": "string"}, "x": {"type": "number"}, "y": {"type": "number"}, "w": {"type": "number"}, "h": {"type": "number"}, "d": {"type": "number"}, "r": {"type": "number"}, "text": {"type": "string"}, "points": {"type": "array"}, "layer": {"type": "string"}}), &["type"]),
        },
        CommandInfo { name: "import_file", description: "Import a DXF or SVG file (absolute path). Shapes are grouped and placed at the sheet corner unless place=false.", schema: || obj(json!({"path": {"type": "string"}, "place": {"type": "boolean"}}), &["path"]) },
        CommandInfo {
            name: "trace_image",
            description: "Turn a PNG/JPG into cut paths. mode: outline (dark shapes → closed cuts, default) | posterize (levels 2-6 tones, one layer each: stacked/layered art) | centerline (line drawings → single open paths down the middle of each stroke: etch/score) | edges (photo → edge lines). quality: fast | fine (default, 2× upscale + smoothing) | max (3×, slowest, smoothest). threshold 0-255 (dark = metal), adaptive=true for uneven lighting/photos of paper, invert to cut the light parts, width = width of the traced artwork in doc units (fit_width=false: of the whole picture), main_only=true keeps just the biggest piece and its holes (drops background specks and islands that would fall out; best for photos of finished metal art), smooth = curve-fit tolerance (doc units), speckle = ignore blobs under N px, edge = edge sensitivity 0-100.",
            schema: || obj(json!({"path": {"type": "string"}, "mode": {"type": "string", "enum": ["outline", "posterize", "centerline", "edges"]}, "quality": {"type": "string", "enum": ["fast", "fine", "max"]}, "threshold": {"type": "integer"}, "adaptive": {"type": "boolean"}, "width": {"type": "number"}, "invert": {"type": "boolean"}, "speckle": {"type": "integer"}, "smooth": {"type": "number"}, "levels": {"type": "integer"}, "edge": {"type": "integer"}, "main_only": {"type": "boolean"}, "fit_width": {"type": "boolean"}}), &["path"]),
        },
        CommandInfo {
            name: "straighten_image",
            description: "Flatten a phone photo of a drawing on paper taken at an angle, so it traces at true size. path (photo), paper letter|legal|tabloid|a4|a3 (or width+height in doc units), corners [[x,y]×4] in picture pixels (omit to find the paper automatically), out (PNG path to write; default beside the photo as name-straightened.png). Then trace_image the output with fit_width=false and width = the paper width.",
            schema: || obj(json!({"path": {"type": "string"}, "paper": {"type": "string"}, "width": {"type": "number"}, "height": {"type": "number"}, "corners": {"type": "array"}, "out": {"type": "string"}}), &["path"]),
        },
        CommandInfo {
            name: "halftone_image",
            description: "Turn a photo into a halftone of round holes (bigger = darker). width, pitch (spacing), min_d, max_d, border in doc units; invert; gamma (contrast).",
            schema: || obj(json!({"path": {"type": "string"}, "width": {"type": "number"}, "pitch": {"type": "number"}, "min_d": {"type": "number"}, "max_d": {"type": "number"}, "border": {"type": "number"}, "invert": {"type": "boolean"}, "gamma": {"type": "number"}}), &["path"]),
        },
        CommandInfo {
            name: "generate_part",
            description: "Make a parametric part: Flange, Gusset, Bracket, Gear, Sprocket, Sign, Mandala, Bolt circle, Kerf test. params uses the generator's own names (lengths in doc units); call with list=true to see them.",
            schema: || obj(json!({"kind": {"type": "string"}, "params": {"type": "object"}, "x": {"type": "number"}, "y": {"type": "number"}, "list": {"type": "boolean"}}), &["kind"]),
        },
        CommandInfo {
            name: "transform",
            description: "Move/rotate/scale/mirror shapes. ids (omit = all). translate [dx,dy], rotate degrees CCW about the selection centre, scale factor, mirror 'x' or 'y', move_to [x,y] puts the bounding-box corner there.",
            schema: || obj(json!({"ids": {"type": "array", "items": {"type": "integer"}}, "translate": {"type": "array"}, "rotate": {"type": "number"}, "scale": {"type": "number"}, "mirror": {"type": "string"}, "move_to": {"type": "array"}}), &[]),
        },
        CommandInfo { name: "delete", description: "Delete shapes by id. To delete every shape, pass all: true instead of ids.", schema: || obj(json!({"ids": {"type": "array", "items": {"type": "integer"}}, "all": {"type": "boolean"}}), &[]) },
        CommandInfo { name: "join", description: "Join open paths whose ends touch (within tolerance, doc units) into longer paths / closed loops. ids omitted = all.", schema: || obj(json!({"ids": {"type": "array"}, "tolerance": {"type": "number"}}), &[]) },
        CommandInfo { name: "trim", description: "Trim at a point: removes the piece of the nearest line/arc around x,y back to where other shapes cross it (like CAD trim). Coordinates in doc units.", schema: || obj(json!({"x": {"type": "number"}, "y": {"type": "number"}}), &["x", "y"]) },
        CommandInfo { name: "find_problems", description: "Look for bits that will cut badly: little loops, big self-crossings, doubled nodes, tiny jogs, spikes, specks and small gaps. ids omitted = everything visible. Lists each with its shape, place and size.", schema: || obj(json!({"ids": {"type": "array"}}), &[]) },
        CommandInfo { name: "fix_problems", description: "Fix what find_problems found (loops removed, nodes merged, specks deleted, gaps closed). Big crossings may be on purpose, so they're only reported. Text shapes are left alone. kind: loop, doubled, tiny, spike, speck or gap (omitted = all).", schema: || obj(json!({"ids": {"type": "array"}, "kind": {"type": "string"}}), &[]) },
        CommandInfo { name: "remove_duplicates", description: "Delete shapes stacked exactly on top of others (common in downloaded DXFs; they'd be cut twice). ids omitted = all.", schema: || obj(json!({"ids": {"type": "array"}}), &[]) },
        CommandInfo { name: "set_lead", description: "Give shapes their own lead-in (overrides the operation's): kind arc|line|none|default, length in doc units (arc radius or line length). start = [x,y] sets where the cut starts (nearest point on the outline); start=false clears it.", schema: || obj(json!({"ids": {"type": "array"}, "kind": {"type": "string", "enum": ["arc", "line", "none", "default"]}, "length": {"type": "number"}, "start": {}}), &["ids"]) },
        CommandInfo { name: "make_sign", description: "Make a sign ready to cut as one piece. style cutout (letters cut out of a plate, bridges added) | connected (the letters are the sign, joined by rails and an optional frame). border none|plain|rounded|double. line1, line2 (optional), font, bold, size (cap height of line 1, doc units), line2_scale (0.15-1), margin, web (frame/rail/bridge width), holes (0/2/4), hole_d, top_rail. Placed beside what's on the sheet; returns ids and notes.", schema: || obj(json!({"line1": {"type": "string"}, "line2": {"type": "string"}, "font": {"type": "string"}, "bold": {"type": "boolean"}, "size": {"type": "number"}, "line2_scale": {"type": "number"}, "style": {"type": "string", "enum": ["cutout", "connected"]}, "border": {"type": "string", "enum": ["none", "plain", "rounded", "double"]}, "margin": {"type": "number"}, "web": {"type": "number"}, "holes": {"type": "integer"}, "hole_d": {"type": "number"}, "top_rail": {"type": "boolean"}}), &["line1"]) },
        CommandInfo { name: "make_monogram", description: "Make a monogram: a big initial welded into a ring, with the name (and an optional subtitle like EST. 2024) cut into a ribbon banner. initial, name, subtitle, font, initial_font, bold, diameter, ring (true/false), ring_w, name_size, holes (hanging holes 0/1/2), hole_d. Doc units. One piece; returns ids and notes.", schema: || obj(json!({"initial": {"type": "string"}, "name": {"type": "string"}, "subtitle": {"type": "string"}, "font": {"type": "string"}, "initial_font": {"type": "string"}, "bold": {"type": "boolean"}, "diameter": {"type": "number"}, "ring": {"type": "boolean"}, "ring_w": {"type": "number"}, "name_size": {"type": "number"}, "holes": {"type": "integer"}, "hole_d": {"type": "number"}}), &["initial"]) },
        CommandInfo { name: "make_stack", description: "Turn the selected art (ids) into stacked-layer art: the art on top, solid backing layer(s) under it that grow by margin, and spacer bolt holes through every layer where the top has metal. layers 2|3, margin, holes (count), hole_d, web (metal around a hole), gap (between layers on the sheet). Doc units. Layers go on their own layers named Stack 1 (top), Stack 2 …; returns ids per layer.", schema: || obj(json!({"ids": {"type": "array"}, "layers": {"type": "integer"}, "margin": {"type": "number"}, "holes": {"type": "integer"}, "hole_d": {"type": "number"}, "web": {"type": "number"}, "gap": {"type": "number"}}), &[]) },
        CommandInfo { name: "text_on_path", description: "Put text along a shape (id): a line, arc, circle, spline, any outline. Closed shapes: text stands outside, centred on top (flip=true: inside, along the bottom). text, font, bold, size (cap height), offset (from the curve), align left|center|right, flip, start (extra distance along). The text stays linked to that curve shape (a copy is kept in the text); returns the new id.", schema: || obj(json!({"id": {"type": "integer"}, "text": {"type": "string"}, "font": {"type": "string"}, "bold": {"type": "boolean"}, "size": {"type": "number"}, "offset": {"type": "number"}, "align": {"type": "string", "enum": ["left", "center", "right"]}, "flip": {"type": "boolean"}, "start": {"type": "number"}}), &["id", "text"]) },
        CommandInfo { name: "array", description: "Grid copies of shapes: cols × rows with gap (doc units) between their bounding boxes. common_line=true sets the gap to one kerf and turns on common-line cutting so shared edges are cut once.", schema: || obj(json!({"ids": {"type": "array"}, "cols": {"type": "integer"}, "rows": {"type": "integer"}, "gap": {"type": "number"}, "common_line": {"type": "boolean"}}), &["cols"]) },
        CommandInfo { name: "duplicate", description: "Copy shapes, offset by [dx,dy] in doc units. Returns new ids.", schema: || obj(json!({"ids": {"type": "array"}, "offset": {"type": "array"}}), &["ids"]) },
        CommandInfo { name: "boolean", description: "Union / subtract / intersect closed shapes (first id is the base).", schema: || obj(json!({"ids": {"type": "array"}, "op": {"type": "string", "enum": ["union", "subtract", "intersect"]}}), &["ids", "op"]) },
        CommandInfo { name: "offset", description: "Offset outlines by distance (doc units, positive = grow). keep=true keeps originals.", schema: || obj(json!({"ids": {"type": "array"}, "distance": {"type": "number"}, "keep": {"type": "boolean"}}), &["ids", "distance"]) },
        CommandInfo { name: "fillet", description: "Round (or chamfer=true) sharp line-line corners of shapes. radius in doc units.", schema: || obj(json!({"ids": {"type": "array"}, "radius": {"type": "number"}, "chamfer": {"type": "boolean"}}), &["radius"]) },
        CommandInfo { name: "simplify", description: "Re-fit dense paths (traced/downloaded art) into fewer lines and arcs within tolerance (doc units). Returns vertex counts.", schema: || obj(json!({"ids": {"type": "array"}, "tolerance": {"type": "number"}}), &[]) },
        CommandInfo { name: "run_script", description: "Run a Rhai script that draws shapes (doc units): circle(x,y,d) rect(x,y,w,h) rrect(x,y,w,h,r) line(x1,y1,x2,y2) polygon(x,y,r,n) star(x,y,r,n,ratio) slot(x1,y1,x2,y2,w) ellipse(x,y,rx,ry) arc(x,y,r,start_deg,sweep_deg) poly([[x,y],..],closed) text(s,x,y,size) text_arc(s,cx,cy,size,r); math: sin cos sqrt abs pow rad deg rand() seed(n). Loops/variables are normal Rhai. Result is added as one group.", schema: || obj(json!({"code": {"type": "string"}}), &["code"]) },
        CommandInfo { name: "pattern_fill", description: "Fill a closed shape (id) with a grid of holes — speaker grilles, lightening, decoration. kind: circle/hexagon/square/diamond/slot; size, pitch, margin in doc units; stagger (honeycomb); angle degrees. Avoids existing holes inside the shape.", schema: || obj(json!({"id": {"type": "integer"}, "kind": {"type": "string"}, "size": {"type": "number"}, "pitch": {"type": "number"}, "margin": {"type": "number"}, "stagger": {"type": "boolean"}, "angle": {"type": "number"}}), &["id"]) },
        CommandInfo { name: "weld", description: "Merge overlapping shapes (script text, layered art) into one clean outline set so overlaps aren't cut through.", schema: || obj(json!({"ids": {"type": "array"}}), &[]) },
        CommandInfo { name: "backing_plate", description: "Make a solid plate around art: offsets the selected shapes' outlines by distance (doc units) and merges them. Great for turning letters or silhouettes into one connected piece.", schema: || obj(json!({"ids": {"type": "array"}, "distance": {"type": "number"}}), &["distance"]) },
        CommandInfo { name: "add_bridges", description: "Stencil bridges so islands (letter centres) stay attached. width in doc units.", schema: || obj(json!({"ids": {"type": "array"}, "width": {"type": "number"}, "vertical": {"type": "boolean"}}), &["ids"]) },
        CommandInfo { name: "nest", description: "True-shape nest shapes onto the sheet, around anything already on it. spacing/margin in doc units, rotation_step degrees (0 = none). copies = total quantity of the given shapes; fill=true adds as many copies as fit on one sheet. sheets = how many sheets it may use (overflow goes onto sheet 2, 3, …). gravity 'left' (leftover is a strip on the right, default) or 'bottom'. thorough=false tries only one part order. fill_holes=false keeps parts out of other parts' holes.", schema: || obj(json!({"fill_holes": {"type": "boolean"}, "ids": {"type": "array"}, "spacing": {"type": "number"}, "margin": {"type": "number"}, "rotation_step": {"type": "number"}, "copies": {"type": "integer"}, "fill": {"type": "boolean"}, "sheets": {"type": "integer"}, "gravity": {"type": "string", "enum": ["left", "bottom"]}, "thorough": {"type": "boolean"}}), &[]) },
        CommandInfo { name: "leftover", description: "Measure the usable leftover of a sheet (1-based) after its parts are cut: strip=true gives the biggest clean rectangle on the right or top, otherwise an outline that hugs the parts. save=name stores it in the remnant library.", schema: || obj(json!({"sheet": {"type": "integer"}, "strip": {"type": "boolean"}, "save": {"type": "string"}}), &[]) },
        CommandInfo { name: "list_remnants", description: "List saved remnants (leftover sheet pieces).", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "use_remnant", description: "Make a saved remnant the sheet (by name or index). delete=true removes it from the library instead.", schema: || obj(json!({"name": {"type": "string"}, "index": {"type": "integer"}, "delete": {"type": "boolean"}}), &[]) },
        CommandInfo { name: "list_operations", description: "List cut operations with their settings (doc units).", schema: || obj(json!({}), &[]) },
        CommandInfo {
            name: "set_operation",
            description: "Create or change a cut operation. index omitted = add new. Fields (doc units, feed per minute): name, enabled, side(auto/outside/inside/online), tool (cut chart name), kerf, feed, amps, pierce_height, cut_height, pierce_delay, thc, ihs, lead_in(none/line/arc), lead_in_length, lead_out, lead_out_length, overcut, layers [names], tabs (micro-joints per part), tab_width, tab_max_size (tabs only on parts smaller than this; 0 = all), corner_lock (THC off through sharp corners/tight arcs: H0…H1), corner_lock_angle (deg), corner_lock_dist, corner_lock_radius, common_line (cut shared edges of parts spaced one kerf apart only once), order (optimized/nearest/left_to_right/bottom_to_top), hole_rules (size groups: [{name, enabled, limit, unit Length|Kerf|Thickness, action Normal|Undersize|BestEffort|OnLine|Mark|Skip, feed_pct, thc_off, center_pierce, lead_out, circles_only (round holes only), undersize_d (cut diameter for Undersize, doc units)}]).",
            schema: || obj(json!({"index": {"type": "integer"}, "name": {"type": "string"}, "tool": {"type": "string"}, "side": {"type": "string"}, "kerf": {"type": "number"}, "feed": {"type": "number"}}), &[]),
        },
        CommandInfo { name: "remove_operation", description: "Remove an operation by index.", schema: || obj(json!({"index": {"type": "integer"}}), &["index"]) },
        CommandInfo { name: "list_library", description: "List machine profiles, post-processors and cut chart entries.", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "set_machine", description: "Choose the machine profile by name.", schema: || obj(json!({"name": {"type": "string"}}), &["name"]) },
        CommandInfo { name: "list_parts", description: "List the user's saved parts library (name, size).", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "insert_part", description: "Insert a saved library part by name at x,y (doc units). Returns ids.", schema: || obj(json!({"name": {"type": "string"}, "x": {"type": "number"}, "y": {"type": "number"}}), &["name"]) },
        CommandInfo { name: "save_part", description: "Save shapes (ids) to the user's parts library under name.", schema: || obj(json!({"ids": {"type": "array"}, "name": {"type": "string"}}), &["ids", "name"]) },
        CommandInfo { name: "sketch_from_shapes", description: "Convert shapes into one constraint sketch (points shared by lines/arcs, H/V and tangent constraints added). Returns the sketch id and its info.", schema: || obj(json!({"ids": {"type": "array"}}), &["ids"]) },
        CommandInfo { name: "sketch_info", description: "A sketch's points [x,y], curves (line a b / arc c a b / circle c r), constraints with index and value, and degrees of freedom.", schema: || obj(json!({"id": {"type": "integer"}}), &["id"]) },
        CommandInfo { name: "sketch_constrain", description: "Add a constraint to sketch id. kind: horizontal|vertical (curve) · parallel|perpendicular|equal|tangent (curves a,b) · coincident (points a,b: the two become one point, so later point indices shift) · point_on_curve (point, curve) · midpoint (point, curve) · distance|hdistance|vdistance (points a,b, value) · length|radius (curve, value) · concentric|collinear (curves a,b) · diameter (curve, value) · point_line_distance (point, curve, value) · line_distance (curves a,b, value) · angle (curves a,b, value degrees; measured at the shared corner) · symmetric (points a,b, curve = mirror line) · construction (curve; toggles reference geometry that is never cut) · fix (point). Lengths in doc units. Fails (and is not added) if it conflicts.", schema: || obj(json!({"id": {"type": "integer"}, "kind": {"type": "string"}, "a": {"type": "integer"}, "b": {"type": "integer"}, "point": {"type": "integer"}, "curve": {"type": "integer"}, "value": {"type": "number"}}), &["id", "kind"]) },
        CommandInfo { name: "sketch_edit", description: "Edit sketch id. op: fillet (point, radius: rounds the corner where two lines meet, tangent + radius dimension) · mirror (curves [..], axis = line: copies tied by symmetry) · offset (curves [..], distance; + = outward/left, circles stay concentric). Lengths in doc units. Returns new curve indices.", schema: || obj(json!({"id": {"type": "integer"}, "op": {"type": "string", "enum": ["fillet", "mirror", "offset"]}, "point": {"type": "integer"}, "radius": {"type": "number"}, "curves": {"type": "array"}, "axis": {"type": "integer"}, "distance": {"type": "number"}}), &["id", "op"]) },
        CommandInfo { name: "sketch_set_dimension", description: "Change dimension number `index` of sketch id to value (doc units or degrees) and re-solve.", schema: || obj(json!({"id": {"type": "integer"}, "index": {"type": "integer"}, "value": {"type": "number"}}), &["id", "index", "value"]) },
        CommandInfo { name: "toolpath", description: "Generate toolpaths; returns cuts, pierces, lengths, time estimate and warnings.", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "post_gcode", description: "Post-process to G-code for the current machine. path = where to write the file (optional). dry_run=true disables the torch and THC (motion test). Runs the job check first: refuses when the program would be unsafe (shapes off the table, pierce height below cut height…) unless force=true; other problems come back as warnings. Returns the first lines and stats.", schema: || obj(json!({"path": {"type": "string"}, "max_lines": {"type": "integer"}, "dry_run": {"type": "boolean"}, "force": {"type": "boolean", "description": "Write even when the check finds something unsafe. Only when the user has confirmed."}}), &[]) },
        CommandInfo { name: "twin_check", description: "Run the posted program through the machine simulation (digital twin): real torch heights through IHS probing, pierce and cut, torch and THC on/off. Returns run time, firings, pierce/cut heights seen and any problems (e.g. torch driven into the plate).", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "design_check", description: "The job check the app runs before saving G-code: shapes off the table or sheet, cut chart not matching the sheet, pierce/cut heights, feed typos, hidden or reference layers, open paths, sub-kerf features, duplicates, pieces that drop free. Each line starts with UNSAFE, warning or note.", schema: || obj(json!({}), &[]) },
        CommandInfo { name: "export", description: "Export the drawing as DXF or SVG to path.", schema: || obj(json!({"path": {"type": "string"}, "format": {"type": "string", "enum": ["dxf", "svg"]}}), &["path"]) },
        CommandInfo { name: "save_project", description: "Save the project (.sfg JSON) to path.", schema: || obj(json!({"path": {"type": "string"}}), &["path"]) },
        CommandInfo { name: "open_project", description: "Open a .sfg project from path.", schema: || obj(json!({"path": {"type": "string"}}), &["path"]) },
        CommandInfo { name: "job_sheet", description: "Write a printable HTML job sheet (preview, machine, cut settings, time, pierces, consumable use) to path.", schema: || obj(json!({"path": {"type": "string"}, "title": {"type": "string"}}), &["path"]) },
        CommandInfo { name: "preview_svg", description: "Render the drawing (and toolpath) to an SVG file at path for a quick look.", schema: || obj(json!({"path": {"type": "string"}, "toolpath": {"type": "boolean"}}), &["path"]) },
    ]
}

/// A number parameter. Non-finite or absurd values (beyond ±1e9) count as missing, so they can't
/// reach the geometry or the G-code.
fn num(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(|v| v.as_f64()).filter(|x| x.is_finite() && x.abs() < 1e9)
}
fn s<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k).and_then(|v| v.as_str())
}
fn pt(p: &Value, k: &str) -> Option<V2> {
    let a = p.get(k)?.as_array()?;
    let ok = |x: f64| (x.is_finite() && x.abs() < 1e9).then_some(x);
    Some(v2(ok(a.first()?.as_f64()?)?, ok(a.get(1)?.as_f64()?)?))
}
/// The shapes a command works on: `ids` omitted = every shape. A single number is one shape;
/// anything else that isn't a list of ids means none (never "everything" by accident).
fn ids(doc: &Document, p: &Value) -> Vec<Id> {
    let id = |x: &Value| x.as_u64().or_else(|| x.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 9e15).map(|f| f as u64));
    match p.get("ids") {
        None => doc.entities.iter().map(|e| e.id).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(id).collect(),
        Some(x @ Value::Number(_)) => id(x).into_iter().collect(),
        Some(_) => vec![],
    }
}
fn bbox_json(u: Units, b: &BBox) -> Value {
    if b.is_empty() {
        return Value::Null;
    }
    json!({"x": round(u.from_mm(b.min.x)), "y": round(u.from_mm(b.min.y)), "w": round(u.from_mm(b.w())), "h": round(u.from_mm(b.h()))})
}
fn round(v: f64) -> f64 {
    (v * 10000.0).round() / 10000.0
}

pub fn machine_of<'a>(doc: &Document, ctx: &'a ApiCtx) -> Option<&'a Machine> {
    ctx.machines.iter().find(|m| m.name == doc.machine).or(ctx.machines.first())
}

/// Run one API command. All or nothing: a command that fails leaves the drawing exactly as it
/// was (no half-made operation, no stray layer).
pub fn execute(doc: &mut Document, ctx: &ApiCtx, method: &str, p: &Value) -> Result<Value, String> {
    const READ_ONLY: [&str; 13] = ["find_problems", "summary", "list_shapes", "list_operations", "list_library", "list_parts", "list_remnants", "design_check", "preview_svg", "sketch_info", "post_gcode", "toolpath", "job_sheet"];
    if READ_ONLY.contains(&method) {
        return execute_inner(doc, ctx, method, p);
    }
    let before = doc.clone();
    let r = execute_inner(doc, ctx, method, p);
    if r.is_err() {
        *doc = before;
    }
    r
}

fn execute_inner(doc: &mut Document, ctx: &ApiCtx, method: &str, p: &Value) -> Result<Value, String> {
    let u = doc.units;
    let mm = |v: f64| u.to_mm(v);
    match method {
        "summary" => {
            let tp = cam::generate(doc);
            let m = machine_of(doc, ctx);
            let st = m.map(|m| tp.stats(doc, m.rapid, m.touch_off_time()));
            Ok(json!({
                "units": if u == Units::Inch { "inch" } else { "mm" },
                "sheet": {"w": round(u.from_mm(doc.sheet.w)), "h": round(u.from_mm(doc.sheet.h)), "material": doc.sheet.material, "thickness": round(u.from_mm(doc.sheet.thickness))},
                "machine": doc.machine,
                "layers": doc.layers.iter().map(|l| json!({"name": l.name, "cut": l.cut, "shapes": doc.entities.iter().filter(|e| e.layer == l.id).count()})).collect::<Vec<_>>(),
                "shapes": doc.entities.len(),
                "bbox": bbox_json(u, &doc.bbox()),
                "operations": doc.operations.iter().map(|o| o.name.clone()).collect::<Vec<_>>(),
                "cuts": tp.cuts.len(),
                "estimated_seconds": st.map(|s| s.seconds.round()),
                "warnings": tp.warnings,
                "notes": tp.notes,
            }))
        }
        "list_shapes" => {
            let limit = p.get("limit").and_then(|v| v.as_u64()).unwrap_or(200) as usize;
            let list: Vec<Value> = doc
                .entities
                .iter()
                .take(limit)
                .map(|e| {
                    json!({
                        "id": e.id,
                        "layer": doc.layer(e.layer).map(|l| l.name.clone()),
                        "kind": e.kind_name(),
                        "group": e.group,
                        "bbox": bbox_json(u, &e.bbox()),
                        "closed": e.contours.iter().filter(|c| c.closed).count(),
                        "open": e.contours.iter().filter(|c| !c.closed).count(),
                    })
                })
                .collect();
            Ok(json!({"total": doc.entities.len(), "shapes": list}))
        }
        "new_document" => {
            let mut d = Document::default();
            d.units = doc.units;
            d.machine = doc.machine.clone();
            d.sheet = doc.sheet.clone();
            // Keep the operation that cuts the parts out (not an etch that happens to be first).
            let main = doc.operations.iter().find(|o| o.side != CutSide::OnLine).or(doc.operations.first()).cloned().unwrap_or_default();
            d.operations.push(main);
            d.upgrade();
            *doc = d;
            Ok(json!({"ok": true}))
        }
        "set_sheet" => {
            if let Some(un) = s(p, "units") {
                let un = un.trim().to_ascii_lowercase();
                doc.units = if un.starts_with('m') { Units::Mm } else if un.starts_with("in") || un == "\"" { Units::Inch } else { return Err(format!("units: \"in\" or \"mm\" (got \"{un}\")")) };
            }
            let u = doc.units;
            if let Some(w) = num(p, "width") {
                doc.sheet.w = u.to_mm(w);
            }
            if let Some(h) = num(p, "height") {
                doc.sheet.h = u.to_mm(h);
            }
            if let Some(t) = num(p, "thickness") {
                doc.sheet.thickness = u.to_mm(t);
            }
            if let Some(m) = s(p, "material") {
                doc.sheet.material = m.into();
            }
            if let Some(n) = p.get("sheets").and_then(|v| v.as_u64()) {
                doc.sheet_count = (n as usize).clamp(1, 100);
            }
            if p.get("full_sheet").and_then(|v| v.as_bool()).unwrap_or(false) {
                doc.sheet.outline = None;
            }
            Ok(json!({"ok": true, "sheets": doc.sheet_count, "remnant": doc.sheet.outline.is_some()}))
        }
        "add_shape" => {
            let kind = s(p, "type").ok_or("missing type")?;
            let g = |k: &str| num(p, k).map(mm).unwrap_or(0.0);
            let prim = match kind {
                "rect" | "rectangle" => Prim::Rect { a: v2(g("x"), g("y")), b: v2(g("x") + g("w"), g("y") + g("h")), radius: g("radius") },
                "circle" => {
                    let d = num(p, "d").or(num(p, "diameter")).map(mm).or(num(p, "r").map(|r| mm(r) * 2.0)).ok_or("circle needs d")?;
                    Prim::Circle { c: v2(g("x"), g("y")), r: d / 2.0 }
                }
                "line" => Prim::Line { a: v2(g("x1"), g("y1")), b: v2(g("x2"), g("y2")) },
                "polygon" => Prim::Polygon { c: v2(g("x"), g("y")), r: g("r"), sides: num(p, "sides").unwrap_or(6.0) as usize, rot: num(p, "rotation").unwrap_or(0.0).to_radians() },
                "star" => Prim::Star { c: v2(g("x"), g("y")), r_out: g("r"), r_in: g("r") * num(p, "inner_ratio").unwrap_or(0.45), points: num(p, "points").unwrap_or(5.0) as usize, rot: num(p, "rotation").unwrap_or(90.0).to_radians() },
                "slot" => Prim::Slot { a: v2(g("x1"), g("y1")), b: v2(g("x2"), g("y2")), r: g("width") / 2.0 },
                "ellipse" => Prim::Ellipse { c: v2(g("x"), g("y")), rx: g("rx"), ry: g("ry"), rot: num(p, "rotation").unwrap_or(0.0).to_radians() },
                "arc" => Prim::Arc { c: v2(g("x"), g("y")), r: g("r"), start: num(p, "start").unwrap_or(0.0).to_radians(), sweep: num(p, "sweep").unwrap_or(90.0).to_radians() },
                "text" => {
                    let mut t = TextSpec { text: s(p, "text").unwrap_or("TEXT").into(), size: num(p, "size").map(mm).unwrap_or(25.4), pos: v2(g("x"), g("y")), ..Default::default() };
                    if let Some(f) = s(p, "font") {
                        t.family = f.into();
                    }
                    if let Some(b) = p.get("bold").and_then(|v| v.as_bool()) {
                        t.bold = b;
                    }
                    if let Some(r) = num(p, "arc_radius") {
                        t.arc_radius = mm(r);
                        t.align = crate::text::Align::Center;
                    }
                    t.align = match s(p, "align") {
                        None if t.arc_radius != 0.0 => crate::text::Align::Center,
                        Some("center") => crate::text::Align::Center,
                        Some("right") => crate::text::Align::Right,
                        _ => crate::text::Align::Left,
                    };
                    Prim::Text(t)
                }
                "polyline" => {
                    let pts: Vec<V2> = p
                        .get("points")
                        .and_then(|v| v.as_array())
                        .ok_or("polyline needs points")?
                        .iter()
                        .filter_map(|q| Some(v2(mm(q.get(0)?.as_f64()?), mm(q.get(1)?.as_f64()?))))
                        .collect();
                    let closed = p.get("closed").and_then(|v| v.as_bool()).unwrap_or(true);
                    let layer = layer_for(doc, p);
                    let id = doc.add_entity(layer, vec![Contour::polyline(&pts, closed)], None);
                    return Ok(json!({"id": id}));
                }
                other => return Err(format!("unknown shape type '{other}'")),
            };
            let cs = prim.build(ctx.fonts);
            if cs.is_empty() {
                return Err("shape produced no geometry (fonts unavailable?)".into());
            }
            let layer = layer_for(doc, p);
            let id = doc.add_entity(layer, cs, Some(prim));
            Ok(json!({"id": id, "bbox": bbox_json(u, &doc.entity(id).unwrap().bbox())}))
        }
        "import_file" => {
            let path = s(p, "path").ok_or("missing path")?;
            let place = p.get("place").and_then(|v| v.as_bool()).unwrap_or(true);
            let pathb = std::path::Path::new(path);
            let ext = pathb.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let opts = crate::import::ImportOpts { unitless_scale: u.scale(), ..Default::default() };
            let imp = match ext.as_str() {
                "dxf" => crate::import::import_dxf(pathb, &opts)?,
                // read_file also finds files picked or dropped in the browser version.
                "svg" => crate::import::import_svg(&crate::util::read_file(pathb).map_err(|e| e.to_string())?, None, &opts)?,
                _ => return Err(format!("unsupported: .{ext}")),
            };
            let name = pathb.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let warnings = imp.warnings.clone();
            let ids = add_imported(doc, imp, &name, place);
            Ok(json!({"ids": ids, "count": ids.len(), "bbox": bbox_json(u, &doc.bbox_of(&ids)), "warnings": warnings}))
        }
        "straighten_image" => {
            use crate::raster;
            let path = std::path::Path::new(s(p, "path").ok_or("missing path")?);
            let img = crate::import::load_image(path)?;
            let corners = match p.get("corners").and_then(|v| v.as_array()) {
                Some(a) => {
                    let pts: Vec<V2> = a.iter().filter_map(|q| Some(v2(q.get(0)?.as_f64()?, q.get(1)?.as_f64()?))).collect();
                    raster::order_corners(&pts).ok_or("corners: four [x,y] points in picture pixels")?
                }
                None => raster::find_paper(&img).ok_or("couldn't find a sheet of paper in the photo: pass corners")?,
            };
            let (mut pw, mut ph): (f64, f64) = match s(p, "paper").map(|x| x.to_lowercase()) {
                Some(x) if x == "letter" => (215.9, 279.4),
                Some(x) if x == "legal" => (215.9, 355.6),
                Some(x) if x == "tabloid" => (279.4, 431.8),
                Some(x) if x == "a4" => (210.0, 297.0),
                Some(x) if x == "a3" => (297.0, 420.0),
                Some(x) => return Err(format!("unknown paper '{x}': letter, legal, tabloid, a4, a3, or give width and height")),
                None => match (num(p, "width"), num(p, "height")) {
                    (Some(w), Some(h)) => (mm(w), mm(h)),
                    _ => (215.9, 279.4),
                },
            };
            // Standard paper turns to match how it lies in the photo.
            let aspect = raster::estimate_aspect(&corners, img.width(), img.height());
            if s(p, "paper").is_some() {
                (pw, ph) = raster::orient_paper(&corners, img.width(), img.height(), (pw, ph));
            }
            let (ow, oh) = raster::straightened_size(&corners, (pw, ph));
            let flat = raster::warp_perspective(&img, corners, ow, oh)?;
            let out = match s(p, "out") {
                Some(o) => std::path::PathBuf::from(o),
                None => path.with_file_name(format!("{}-straightened.png", path.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default())),
            };
            let mut png = std::io::Cursor::new(Vec::new());
            flat.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
            write_out(&out, &["png"], png.into_inner())?;
            Ok(json!({"out": out.display().to_string(), "pixels": [ow, oh], "paper": [u.from_mm(pw), u.from_mm(ph)], "corners": corners.iter().map(|c| [c.x.round(), c.y.round()]).collect::<Vec<_>>(), "measured_aspect": (aspect * 1000.0).round() / 1000.0, "next": "trace_image with fit_width=false and width = paper width"}))
        }
        "trace_image" => {
            use crate::raster::{RasterOpts, TraceMode, TraceQuality};
            let path = s(p, "path").ok_or("missing path")?;
            let img = crate::import::load_image(std::path::Path::new(path))?;
            let mut o = RasterOpts::default();
            if let Some(m) = s(p, "mode") {
                o.mode = match m {
                    "outline" => TraceMode::Outline,
                    "posterize" => TraceMode::Posterize,
                    "centerline" | "centreline" => TraceMode::Centerline,
                    "edges" => TraceMode::Edges,
                    _ => return Err("mode must be outline, posterize, centerline or edges".into()),
                };
            }
            if let Some(q) = s(p, "quality") {
                o.quality = match q {
                    "fast" => TraceQuality::Fast,
                    "max" => TraceQuality::Max,
                    _ => TraceQuality::Fine,
                };
            }
            if let Some(t) = num(p, "threshold") {
                o.threshold = t.clamp(1.0, 254.0) as u8;
            }
            if let Some(w) = num(p, "width") {
                o.width_mm = mm(w);
            }
            if let Some(i) = p.get("invert").and_then(|v| v.as_bool()) {
                o.invert = i;
            }
            if let Some(a) = p.get("adaptive").and_then(|v| v.as_bool()) {
                o.adaptive = a;
            }
            if let Some(a) = p.get("main_only").and_then(|v| v.as_bool()) {
                o.main_only = a;
            }
            if let Some(a) = p.get("fit_width").and_then(|v| v.as_bool()) {
                o.fit_width = a;
            }
            if let Some(sp) = num(p, "speckle") {
                o.speckle = sp.max(0.0) as usize;
            }
            if let Some(v) = num(p, "smooth") {
                o.smooth = mm(v).max(0.0);
            }
            if let Some(v) = num(p, "levels") {
                o.levels = (v as usize).clamp(2, 6);
            }
            if let Some(v) = num(p, "edge") {
                o.edge = v.clamp(0.0, 100.0) as u8;
            }
            let t = web_time::Instant::now();
            let imp = crate::raster::trace(&img, &o)?;
            let warnings = imp.warnings.clone();
            let ids = add_imported(doc, imp, "Trace", true);
            let open = ids.iter().filter_map(|i| doc.entity(*i)).flat_map(|e| e.contours.iter()).filter(|c| !c.closed).count();
            Ok(json!({"ids": ids, "count": ids.len(), "open_paths": open, "bbox": bbox_json(u, &doc.bbox_of(&ids)), "seconds": (t.elapsed().as_secs_f64() * 100.0).round() / 100.0, "warnings": warnings}))
        }
        "halftone_image" => {
            let path = s(p, "path").ok_or("missing path")?;
            let img = crate::import::load_image(std::path::Path::new(path))?;
            let mut o = crate::import::HalftoneOpts::default();
            if let Some(v) = num(p, "width") {
                o.width_mm = mm(v);
            }
            if let Some(v) = num(p, "pitch") {
                o.pitch = mm(v);
            }
            if let Some(v) = num(p, "min_d") {
                o.min_d = mm(v);
            }
            if let Some(v) = num(p, "max_d") {
                o.max_d = mm(v);
            }
            if let Some(v) = num(p, "border") {
                o.border = mm(v);
            }
            if let Some(v) = num(p, "gamma") {
                o.gamma = v;
            }
            if let Some(v) = p.get("invert").and_then(|v| v.as_bool()) {
                o.invert = v;
            }
            let imp = crate::import::halftone(&img, &o);
            let ids = add_imported(doc, imp, "Halftone", true);
            Ok(json!({"ids": ids, "count": ids.len(), "bbox": bbox_json(u, &doc.bbox_of(&ids))}))
        }
        "generate_part" => {
            let kind = s(p, "kind").ok_or("missing kind")?;
            let name = crate::generators::generator_names().iter().find(|n| n.eq_ignore_ascii_case(kind)).ok_or_else(|| format!("unknown generator; choose from {:?}", crate::generators::generator_names()))?;
            let mut params = crate::generators::defaults(name);
            if p.get("list").and_then(|v| v.as_bool()).unwrap_or(false) {
                let list: Vec<Value> = params.0.iter().map(|(k, v)| json!({"name": k, "default": if crate::generators::is_length(k) { round(u.from_mm(*v)) } else { *v }})).collect();
                return Ok(json!({"params": list}));
            }
            if let Some(o) = p.get("params").and_then(|v| v.as_object()) {
                for (k, v) in o {
                    if let Some(x) = v.as_f64() {
                        params.set(k, if crate::generators::is_length(k) { mm(x) } else { x });
                    }
                }
            }
            let cs = match (num(p, "x"), num(p, "y")) {
                (Some(x), Some(y)) => crate::generators::generate(name, &params, v2(mm(x), mm(y))),
                _ => {
                    // No position given: beside what's already there, never on top of it.
                    let cs = crate::generators::generate(name, &params, v2(0.0, 0.0));
                    let bb = cs.iter().fold(crate::geom::BBox::EMPTY, |b, c| b.union(&c.bbox()));
                    let at = placement_for(doc, v2(bb.w(), bb.h()));
                    let xf = crate::geom::Xform::translate(at - bb.min);
                    cs.iter().map(|c| c.transformed(&xf)).collect()
                }
            };
            let layer = layer_for(doc, p);
            let g = doc.add_group(name);
            let mut ids = vec![];
            for c in cs {
                let id = doc.add_entity(layer, vec![c], None);
                doc.entity_mut(id).unwrap().group = Some(g);
                ids.push(id);
            }
            Ok(json!({"ids": ids, "bbox": bbox_json(u, &doc.bbox_of(&ids)), "notes": crate::generators::param_notes(name, &params)}))
        }
        "transform" => {
            let ids = ids(doc, p);
            let bb = doc.bbox_of(&ids);
            if bb.is_empty() {
                return Err("nothing to transform".into());
            }
            let mut xf = Xform::IDENTITY;
            if let Some(t) = pt(p, "translate") {
                xf = xf.then(&Xform::translate(v2(mm(t.x), mm(t.y))));
            }
            if let Some(m) = pt(p, "move_to") {
                xf = xf.then(&Xform::translate(v2(mm(m.x), mm(m.y)) - bb.min));
            }
            let c = Xform::IDENTITY.then(&xf).apply(bb.center());
            if let Some(r) = num(p, "rotate") {
                xf = xf.then(&Xform::about(c, Xform::rotate(r.to_radians())));
            }
            if let Some(sc) = num(p, "scale") {
                xf = xf.then(&Xform::about(c, Xform::scale(sc, sc)));
            }
            match s(p, "mirror") {
                Some("x") => xf = xf.then(&Xform::about(c, Xform::scale(-1.0, 1.0))),
                Some("y") => xf = xf.then(&Xform::about(c, Xform::scale(1.0, -1.0))),
                _ => {}
            }
            doc.transform_entities(&ids, &xf, ctx.fonts);
            Ok(json!({"bbox": bbox_json(u, &doc.bbox_of(&ids))}))
        }
        "delete" => {
            // Deleting everything has to be asked for in so many words.
            if p.get("ids").is_none() && !p.get("all").and_then(|v| v.as_bool()).unwrap_or(false) {
                return Err("say which shapes: ids [..], or all: true to delete every shape".into());
            }
            let ids: Vec<Id> = ids(doc, p).into_iter().filter(|id| doc.entity(*id).is_some()).collect();
            doc.remove_entities(&ids);
            Ok(json!({"deleted": ids.len()}))
        }
        "join" => {
            let ids = ids(doc, p);
            let tol = num(p, "tolerance").map(mm).unwrap_or(0.1);
            let ents: Vec<_> = doc.entities.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
            if ents.is_empty() {
                return Err("no shapes".into());
            }
            let (mut open, mut closed) = (vec![], vec![]);
            for e in &ents {
                for c in &e.contours {
                    if c.closed { closed.push(c.clone()) } else { open.push(c.clone()) }
                }
            }
            let n_open = open.len();
            let joined = crate::import::chain(open, tol);
            let now_closed = joined.iter().filter(|c| c.closed).count();
            doc.remove_entities(&ids);
            let layer = ents[0].layer;
            let new: Vec<Id> = closed.into_iter().chain(joined).map(|c| doc.add_entity(layer, vec![c], None)).collect();
            Ok(json!({"ids": new, "open_before": n_open, "closed_loops_made": now_closed}))
        }
        "trim" => {
            let at = v2(mm(num(p, "x").ok_or("missing x")?), mm(num(p, "y").ok_or("missing y")?));
            let mut best: Option<(Id, usize, f64)> = None;
            for e in &doc.entities {
                if matches!(e.prim, Some(Prim::Sketch(_))) {
                    continue;
                }
                for (ci, c) in e.contours.iter().enumerate() {
                    let d = c.distance(at);
                    if best.is_none_or(|b| d < b.2) {
                        best = Some((e.id, ci, d));
                    }
                }
            }
            let (id, ci, d) = best.ok_or("nothing to trim")?;
            if d > 5.0 {
                return Err("no line/arc within 5 mm of that point".into());
            }
            let target = doc.entity(id).unwrap().contours[ci].clone();
            let cutters: Vec<Contour> = doc.entities.iter().flat_map(|e| e.contours.iter().enumerate().filter(move |(k, _)| !(e.id == id && *k == ci)).map(|(_, c)| c.clone())).collect();
            let refs: Vec<&Contour> = cutters.iter().collect();
            let rest = crate::geom::trim_contour(&target, &refs, at).ok_or("nothing to trim")?;
            let e = doc.entity_mut(id).unwrap();
            e.prim = None;
            e.contours.remove(ci);
            let n = rest.len();
            for (k, r) in rest.into_iter().enumerate() {
                e.contours.insert(ci + k, r);
            }
            if e.contours.is_empty() {
                doc.remove_entities(&[id]);
            }
            Ok(json!({"pieces_left": n}))
        }
        "find_problems" | "fix_problems" => {
            use crate::nodes::{self, ProblemKind as K};
            let ids = p.get("ids").filter(|v| v.is_array()).map(|_| ids(doc, p));
            let lim = nodes::ProblemLimits::default();
            let un = |v: f64| (u.from_mm(v) * 1e4).round() / 1e4;
            let mut out = json!({});
            if method == "fix_problems" {
                let kind = match s(p, "kind") {
                    None => None,
                    Some("loop") => Some(K::Loop),
                    Some("doubled") => Some(K::Doubled),
                    Some("tiny") => Some(K::Tiny),
                    Some("spike") => Some(K::Spike),
                    Some("speck") => Some(K::Speck),
                    Some("gap") => Some(K::Gap),
                    Some(k) => return Err(format!("unknown kind \"{k}\": loop, doubled, tiny, spike, speck or gap")),
                };
                out["fixed"] = json!(nodes::fix_all(doc, ids.as_deref(), &lim, kind));
            }
            let left = nodes::find_problems(doc, ids.as_deref(), &lim);
            out["count"] = json!(left.len());
            out["problems"] = left.iter().take(200).map(|q| json!({"kind": q.kind.label(), "shape": q.entity, "x": un(q.at.x), "y": un(q.at.y), "size": un(q.size), "fix": q.kind.fix_label(), "safe_to_fix": q.kind.auto()})).collect();
            Ok(out)
        }
        "remove_duplicates" => {
            let ids = ids(doc, p);
            Ok(json!({"removed": doc.remove_duplicates(&ids)}))
        }
        "set_lead" => {
            let ids = ids(doc, p);
            let op_lead = doc.operations.first().map(|o| o.lead_in).unwrap_or(cam::Lead::arc(0.15 * 25.4));
            let len = num(p, "length").map(mm).unwrap_or(op_lead.length);
            let kind = s(p, "kind");
            let start = pt(p, "start").map(|q| v2(mm(q.x), mm(q.y)));
            let clear = p.get("start").and_then(|v| v.as_bool()) == Some(false);
            for id in &ids {
                let Some(e) = doc.entity_mut(*id) else { continue };
                if let Some(k) = kind {
                    e.lead_in = match k {
                        "arc" => Some(cam::Lead { kind: cam::LeadKind::Arc, length: len, angle: 90.0 }),
                        "line" => Some(cam::Lead { kind: cam::LeadKind::Line, length: len, angle: 90.0 }),
                        "none" => Some(cam::Lead { kind: cam::LeadKind::None, length: 0.0, angle: 0.0 }),
                        _ => None,
                    };
                }
                if clear {
                    e.start_hints.clear();
                }
                if let Some(w) = start
                    && let Some(c) = e.contours.iter().min_by(|a, b| a.distance(w).total_cmp(&b.distance(w))).cloned()
                    && let Some((sg, t, _)) = c.closest(w)
                {
                    e.start_hints.retain(|h| c.distance(*h) > 6.0);
                    e.start_hints.push(c.seg(sg).at(t));
                }
            }
            Ok(json!({"ok": true, "shapes": ids.len()}))
        }
        "make_sign" | "make_monogram" => {
            use crate::makers::*;
            let fonts = ctx.fonts.ok_or("fonts aren't loaded")?;
            let b = |k: &str| p.get(k).and_then(|v| v.as_bool());
            let made = if method == "make_sign" {
                let mut o = SignOpts::default();
                if let Some(v) = s(p, "line1") {
                    o.line1 = v.into();
                }
                o.line2 = s(p, "line2").unwrap_or("").into();
                if let Some(v) = s(p, "font") {
                    o.family = v.into();
                }
                if let Some(v) = b("bold") {
                    o.bold = v;
                }
                if let Some(v) = num(p, "size") {
                    o.size = mm(v);
                }
                if let Some(v) = num(p, "line2_scale") {
                    o.line2_scale = v;
                }
                if let Some(v) = s(p, "style") {
                    o.style = if v.starts_with('c') && v.contains("onn") { SignStyle::Connected } else { SignStyle::CutOut };
                }
                if let Some(v) = s(p, "border") {
                    o.border = match v {
                        "none" => SignBorder::None,
                        "plain" => SignBorder::Plain,
                        "double" => SignBorder::Double,
                        _ => SignBorder::Rounded,
                    };
                }
                if let Some(v) = num(p, "margin") {
                    o.margin = mm(v);
                }
                if let Some(v) = num(p, "web") {
                    o.web = mm(v);
                }
                if let Some(v) = p.get("holes").and_then(|v| v.as_u64()) {
                    o.holes = v as usize;
                }
                if let Some(v) = num(p, "hole_d") {
                    o.hole_d = mm(v);
                }
                if let Some(v) = b("top_rail") {
                    o.top_rail = v;
                }
                make_sign(fonts, &o)?
            } else {
                let mut o = MonogramOpts::default();
                if let Some(v) = s(p, "initial") {
                    o.initial = v.into();
                }
                o.name = s(p, "name").unwrap_or("").into();
                o.subtitle = s(p, "subtitle").unwrap_or("").into();
                if let Some(v) = s(p, "font") {
                    o.family = v.into();
                }
                if let Some(v) = s(p, "initial_font") {
                    o.initial_family = v.into();
                }
                if let Some(v) = b("bold") {
                    o.bold = v;
                }
                if let Some(v) = num(p, "diameter") {
                    o.diameter = mm(v);
                }
                if let Some(v) = b("ring") {
                    o.ring = v;
                }
                if let Some(v) = num(p, "ring_w") {
                    o.ring_w = mm(v);
                }
                if let Some(v) = num(p, "name_size") {
                    o.name_size = mm(v);
                }
                if let Some(v) = p.get("holes").and_then(|v| v.as_u64()) {
                    o.holes = v as usize;
                }
                if let Some(v) = num(p, "hole_d") {
                    o.hole_d = mm(v);
                }
                make_monogram(fonts, &o)?
            };
            let imp = crate::import::Imported { layers: vec![("Cut".into(), made.contours)], ..Default::default() };
            let ids = add_imported(doc, imp, if method == "make_sign" { "Sign" } else { "Monogram" }, true);
            Ok(json!({"ids": ids, "bbox": bbox_json(u, &doc.bbox_of(&ids)), "notes": made.notes}))
        }
        "make_stack" => {
            use crate::makers::*;
            let ids = ids(doc, p);
            let art: Vec<Contour> = doc.entities.iter().filter(|e| ids.contains(&e.id)).flat_map(|e| e.contours.clone()).collect();
            let mut o = StackOpts::default();
            if let Some(v) = p.get("layers").and_then(|v| v.as_u64()) {
                o.layers = v as usize;
            }
            if let Some(v) = num(p, "margin") {
                o.margin = mm(v);
            }
            if let Some(v) = p.get("holes").and_then(|v| v.as_u64()) {
                o.holes = v as usize;
            }
            if let Some(v) = num(p, "hole_d") {
                o.hole_d = mm(v);
            }
            if let Some(v) = num(p, "web") {
                o.web = mm(v);
            }
            if let Some(v) = num(p, "gap") {
                o.gap = mm(v);
            }
            let st = make_stack(&art, &o)?;
            let out = place_stack(doc, &ids, st.layers, o.gap);
            Ok(json!({"layers": out, "holes": st.holes.len(), "notes": st.notes}))
        }
        "text_on_path" => {
            let fonts = ctx.fonts.ok_or("fonts aren't loaded")?;
            let id = p.get("id").and_then(|v| v.as_u64()).ok_or("missing id (the curve)")?;
            let e = doc.entity(id).ok_or("no such shape")?;
            let curve = e.contours.iter().max_by(|a, b| a.length().total_cmp(&b.length())).cloned().ok_or("that shape has no outline")?;
            let mut t = TextSpec { text: s(p, "text").unwrap_or("TEXT").into(), size: num(p, "size").map(mm).unwrap_or(25.4), path: Some(curve), ..Default::default() };
            if let Some(v) = s(p, "font") {
                t.family = v.into();
            }
            if let Some(v) = p.get("bold").and_then(|v| v.as_bool()) {
                t.bold = v;
            }
            t.path_offset = num(p, "offset").map(mm).unwrap_or(0.0);
            t.path_flip = p.get("flip").and_then(|v| v.as_bool()).unwrap_or(false);
            t.path_start = num(p, "start").map(mm).unwrap_or(0.0);
            t.align = match s(p, "align").unwrap_or("center") {
                "left" => crate::text::Align::Left,
                "right" => crate::text::Align::Right,
                _ => crate::text::Align::Center,
            };
            let cs = fonts.layout(&t);
            if cs.is_empty() {
                return Err("no font could draw that text".into());
            }
            let layer = layer_for(doc, p);
            let nid = doc.add_entity(layer, cs, Some(Prim::Text(t)));
            Ok(json!({"id": nid, "bbox": bbox_json(u, &doc.bbox_of(&[nid]))}))
        }
        "array" => {
            let ids = ids(doc, p);
            let bb = doc.bbox_of(&ids);
            if bb.is_empty() {
                return Err("nothing to copy".into());
            }
            let cols = p.get("cols").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 500) as usize;
            let rows = p.get("rows").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 500) as usize;
            if (cols * rows).saturating_mul(ids.len().max(1)) > 100_000 {
                return Err(format!("{cols} × {rows} copies of {} shapes is too many (over 100,000 shapes): copy fewer shapes or make a smaller array", ids.len()));
            }
            let cl = p.get("common_line").and_then(|v| v.as_bool()).unwrap_or(false);
            let kerf = doc.operations.first().map(|o| o.tool.kerf).unwrap_or(1.5);
            let gap = if cl { kerf } else { num(p, "gap").map(mm).unwrap_or(0.25 * 25.4) };
            let mut all = vec![];
            for r in 0..rows {
                for c in 0..cols {
                    if r == 0 && c == 0 {
                        continue;
                    }
                    all.extend(doc.duplicate(&ids, v2(c as f64 * (bb.w() + gap), r as f64 * (bb.h() + gap))));
                }
            }
            if cl {
                for op in &mut doc.operations {
                    if op.tabs == 0 {
                        op.common_line = true;
                    }
                }
            }
            Ok(json!({"ids": all, "gap": round(u.from_mm(gap))}))
        }
        "duplicate" => {
            let ids = ids(doc, p);
            let off = pt(p, "offset").map(|o| v2(mm(o.x), mm(o.y))).unwrap_or(v2(12.7, 0.0));
            let new = doc.duplicate(&ids, off);
            Ok(json!({"ids": new}))
        }
        "boolean" => {
            let ids = ids(doc, p);
            let op = match s(p, "op") {
                Some("union") => BoolOp::Union,
                Some("subtract") => BoolOp::Subtract,
                Some("intersect") => BoolOp::Intersect,
                _ => return Err("op must be union/subtract/intersect".into()),
            };
            let loops: Vec<Contour> = ids.iter().filter_map(|i| doc.entity(*i)).flat_map(|e| e.contours.iter().filter(|c| c.closed).cloned()).collect();
            if loops.len() < 2 {
                return Err("need two closed shapes".into());
            }
            let layer = doc.entity(ids[0]).map(|e| e.layer).unwrap_or(doc.default_layer());
            let mut base = vec![loops[0].clone()];
            let mut holes = vec![];
            for o in &loops[1..] {
                let mut next = vec![];
                for b in &base {
                    let (pos, neg) = crate::geom::boolean(b, o, op);
                    next.extend(pos);
                    holes.extend(neg);
                }
                base = next;
            }
            doc.remove_entities(&ids);
            base.extend(holes);
            let id = doc.add_entity(layer, base, None);
            Ok(json!({"id": id}))
        }
        "offset" => {
            let ids = ids(doc, p);
            let d = mm(num(p, "distance").ok_or("missing distance")?);
            let keep = p.get("keep").and_then(|v| v.as_bool()).unwrap_or(true);
            let mut new = vec![];
            for id in ids {
                let Some(e) = doc.entity(id).cloned() else { continue };
                let out: Vec<Contour> = e.contours.iter().flat_map(|c| if c.closed { crate::geom::offset_outward(c, d) } else { crate::geom::offset(c, d) }).collect();
                if !keep {
                    doc.remove_entities(&[id]);
                }
                if !out.is_empty() {
                    new.push(doc.add_entity(e.layer, out, None));
                }
            }
            Ok(json!({"ids": new}))
        }
        "fillet" => {
            let ids = ids(doc, p);
            let r = mm(num(p, "radius").ok_or("missing radius")?);
            let ch = p.get("chamfer").and_then(|v| v.as_bool()).unwrap_or(false);
            for id in &ids {
                if let Some(e) = doc.entity_mut(*id) {
                    e.prim = None;
                    for c in &mut e.contours {
                        *c = crate::curves::fillet_corners(c, r, ch);
                    }
                }
            }
            Ok(json!({"shapes": ids.len()}))
        }
        "simplify" => {
            let ids = ids(doc, p);
            let tol = num(p, "tolerance").map(mm).unwrap_or(0.1);
            let (mut before, mut after) = (0, 0);
            for id in &ids {
                if let Some(e) = doc.entity_mut(*id) {
                    e.prim = None;
                    for c in &mut e.contours {
                        before += c.verts.len();
                        *c = crate::curves::simplify(c, tol);
                        after += c.verts.len();
                    }
                }
            }
            Ok(json!({"vertices_before": before, "vertices_after": after}))
        }
        "run_script" => {
            let code = s(p, "code").ok_or("missing code")?;
            let out = crate::script::run(code, u, ctx.fonts)?;
            let layer = layer_for(doc, p);
            let g = doc.add_group("Script");
            let mut ids = vec![];
            for c in out.contours {
                let id = doc.add_entity(layer, vec![c], None);
                doc.entity_mut(id).unwrap().group = Some(g);
                ids.push(id);
            }
            Ok(json!({"ids": ids, "count": ids.len(), "log": out.log, "bbox": bbox_json(u, &doc.bbox_of(&ids))}))
        }
        "pattern_fill" => {
            let id = p.get("id").and_then(|v| v.as_u64()).ok_or("missing id")?;
            let e = doc.entity(id).cloned().ok_or("no such shape")?;
            let boundary = e.contours.iter().filter(|c| c.closed).max_by(|a, b| a.area().abs().total_cmp(&b.area().abs())).cloned().ok_or("shape has no closed outline")?;
            // Existing holes: any other closed contour inside the boundary.
            let bb = boundary.bbox();
            let holes: Vec<Contour> = doc.entities.iter().flat_map(|x| x.contours.iter()).filter(|c| c.closed && **c != boundary && bb.contains_box(&c.bbox())).cloned().collect();
            let mut o = crate::generators::PatternOpts::default();
            o.kind = match s(p, "kind") {
                Some("hexagon") | Some("hex") => crate::generators::PatternKind::Hexagon,
                Some("square") => crate::generators::PatternKind::Square,
                Some("diamond") => crate::generators::PatternKind::Diamond,
                Some("slot") => crate::generators::PatternKind::Slot,
                _ => crate::generators::PatternKind::Circle,
            };
            if let Some(v) = num(p, "size") {
                o.size = mm(v);
            }
            if let Some(v) = num(p, "pitch") {
                o.pitch = mm(v);
            }
            if let Some(v) = num(p, "margin") {
                o.margin = mm(v);
            }
            if let Some(v) = p.get("stagger").and_then(|v| v.as_bool()) {
                o.stagger = v;
            }
            if let Some(v) = num(p, "angle") {
                o.angle = v;
            }
            let cs = crate::generators::pattern_fill(&boundary, &holes, &o);
            let n = cs.len();
            if n == 0 {
                return Err("no room for any holes with these settings".into());
            }
            let nid = doc.add_entity(e.layer, cs, None);
            doc.entity_mut(nid).unwrap().group = e.group;
            Ok(json!({"id": nid, "holes": n}))
        }
        "weld" => {
            let ids = ids(doc, p);
            let ents: Vec<_> = ids.iter().filter_map(|i| doc.entity(*i).cloned()).collect();
            let cs: Vec<Contour> = ents.iter().flat_map(|e| e.contours.clone()).collect();
            let out = crate::generators::weld(&cs, 0.01);
            if out.is_empty() {
                return Err("nothing to weld".into());
            }
            let layer = ents[0].layer;
            doc.remove_entities(&ids);
            let n = out.len();
            let id = doc.add_entity(layer, out, None);
            Ok(json!({"id": id, "contours": n}))
        }
        "backing_plate" => {
            let ids = ids(doc, p);
            let d = mm(num(p, "distance").ok_or("missing distance")?);
            let cs: Vec<Contour> = ids.iter().filter_map(|i| doc.entity(*i)).flat_map(|e| e.contours.clone()).collect();
            let out = crate::generators::outline(&cs, d, true);
            if out.is_empty() {
                return Err("no closed shapes to outline".into());
            }
            let layer = layer_for(doc, p);
            let new: Vec<Id> = out.into_iter().map(|c| doc.add_entity(layer, vec![c], None)).collect();
            Ok(json!({"ids": new}))
        }
        "add_bridges" => {
            let ids = ids(doc, p);
            let w = num(p, "width").map(mm).unwrap_or(2.5);
            let vertical = p.get("vertical").and_then(|v| v.as_bool()).unwrap_or(false);
            let ents: Vec<_> = ids.iter().filter_map(|i| doc.entity(*i).cloned()).collect();
            if ents.is_empty() {
                return Err("no shapes".into());
            }
            let cs: Vec<Contour> = ents.iter().flat_map(|e| e.contours.clone()).collect();
            let out = crate::generators::add_bridges(&cs, w, vertical, false);
            doc.remove_entities(&ids);
            let id = doc.add_entity(ents[0].layer, out, None);
            Ok(json!({"id": id}))
        }
        "nest" => {
            let ids = ids(doc, p);
            let mut o = crate::nest::NestOpts::default();
            if let Some(x) = num(p, "spacing") {
                o.spacing = mm(x);
            }
            if let Some(x) = num(p, "margin") {
                o.margin = mm(x);
            }
            if let Some(x) = num(p, "rotation_step") {
                o.rotation_step = x;
            }
            if let Some(g) = s(p, "gravity") {
                o.gravity = if g.starts_with('b') { crate::nest::Gravity::Bottom } else { crate::nest::Gravity::Left };
            }
            if let Some(t) = p.get("thorough").and_then(|v| v.as_bool()) {
                o.thorough = t;
            }
            if let Some(t) = p.get("fill_holes").and_then(|v| v.as_bool()) {
                o.fill_holes = t;
            }
            let kerf = doc.operations.first().map(|o| o.tool.kerf).unwrap_or(1.5);
            let copies = p.get("copies").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let fill = p.get("fill").and_then(|v| v.as_bool()).unwrap_or(false);
            let sheets = p.get("sheets").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 100) as usize;
            if sheets > 1 && !fill {
                let (r, all) = crate::nest::nest_copies_sheets(doc, &ids, kerf, &o, copies, sheets);
                return Ok(json!({"placed": r.placed(), "per_sheet": r.per_sheet, "unplaced": r.unplaced.len(), "utilisation_pct": r.utilisation.iter().map(|u| (u * 1000.0).round() / 10.0).collect::<Vec<_>>(), "sheets": doc.sheet_count, "ids": all, "summary": r.summary()}));
            }
            if copies > 1 || fill {
                let (r, all) = crate::nest::nest_copies(doc, &ids, kerf, &o, copies, fill);
                return Ok(json!({"placed": r.placed.len(), "unplaced": r.unplaced.len(), "utilisation_pct": (r.utilisation * 1000.0).round() / 10.0, "ids": all}));
            }
            let r = crate::nest::nest(doc, &ids, kerf, &o);
            for (ents, xf) in &r.placed {
                doc.transform_entities(ents, xf, ctx.fonts);
            }
            crate::nest::park_unplaced(doc, &r.unplaced);
            Ok(json!({"placed": r.placed.len(), "unplaced": r.unplaced.len(), "unplaced_note": if r.unplaced.is_empty() { "" } else { "parts that didn't fit were moved beside the sheet" }, "utilisation_pct": (r.utilisation * 1000.0).round() / 10.0}))
        }
        "leftover" => {
            let k = p.get("sheet").and_then(|v| v.as_u64()).unwrap_or(1).max(1) as usize - 1;
            if k >= doc.sheet_count.max(1) {
                return Err(format!("the job has {} sheet(s)", doc.sheet_count.max(1)));
            }
            let strip = p.get("strip").and_then(|v| v.as_bool()).unwrap_or(true);
            let kerf = doc.operations.first().map(|o| o.tool.kerf).unwrap_or(1.5);
            let (c, area) = crate::nest::leftover(doc, k, kerf + 0.25 * 25.4, strip).ok_or("nothing worth keeping on that sheet")?;
            let bb = c.bbox();
            let mut out = json!({"area": round(u.from_mm(u.from_mm(area))), "pct_of_sheet": ((area / (doc.sheet.w * doc.sheet.h)) * 1000.0).round() / 10.0, "bbox": [round(u.from_mm(bb.min.x)), round(u.from_mm(bb.min.y)), round(u.from_mm(bb.max.x)), round(u.from_mm(bb.max.y))], "points": c.verts.len()});
            if let Some(name) = s(p, "save") {
                let dir = ctx.config_dir.as_deref().ok_or("no config folder")?;
                let mut list = crate::library::load_remnants(dir);
                list.push(crate::library::remnant_from(&doc.sheet, &c, strip, name));
                crate::library::save_remnants(dir, &list)?;
                out["saved"] = json!(name);
            }
            Ok(out)
        }
        "list_remnants" => {
            let dir = ctx.config_dir.as_deref().ok_or("no config folder")?;
            let list = crate::library::load_remnants(dir);
            Ok(json!(list.iter().enumerate().map(|(i, r)| json!({"index": i, "name": r.name, "material": r.material, "thickness": round(u.from_mm(r.thickness)), "w": round(u.from_mm(r.w)), "h": round(u.from_mm(r.h)), "shaped": r.outline.is_some(), "area": round(u.from_mm(u.from_mm(r.area()))), "date": r.date})).collect::<Vec<_>>()))
        }
        "use_remnant" => {
            let dir = ctx.config_dir.as_deref().ok_or("no config folder")?;
            let mut list = crate::library::load_remnants(dir);
            let i = match (s(p, "name"), p.get("index").and_then(|v| v.as_u64())) {
                (Some(n), _) => list.iter().position(|r| r.name.eq_ignore_ascii_case(n)).ok_or("no remnant with that name")?,
                (None, Some(i)) if (i as usize) < list.len() => i as usize,
                _ => return Err("give name or index (see list_remnants)".into()),
            };
            if p.get("delete").and_then(|v| v.as_bool()).unwrap_or(false) {
                let r = list.remove(i);
                crate::library::save_remnants(dir, &list)?;
                return Ok(json!({"deleted": r.name}));
            }
            doc.sheet.use_remnant(&list[i]);
            doc.sheet_count = 1;
            Ok(json!({"sheet": list[i].name, "w": round(u.from_mm(doc.sheet.w)), "h": round(u.from_mm(doc.sheet.h)), "shaped": doc.sheet.outline.is_some()}))
        }
        "list_operations" => Ok(json!(doc.operations.iter().enumerate().map(|(i, o)| op_json(doc, i, o)).collect::<Vec<_>>())),
        "set_operation" => {
            let idx = match p.get("index").and_then(|v| v.as_u64()) {
                Some(i) if (i as usize) < doc.operations.len() => i as usize,
                Some(_) => return Err("index out of range".into()),
                None => {
                    doc.operations.push(Operation::default());
                    doc.operations.len() - 1
                }
            };
            let layer_ids: Option<Vec<Id>> = p.get("layers").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|n| n.as_str()).map(|n| doc.layer_named(n)).collect());
            let op = &mut doc.operations[idx];
            if let Some(t) = s(p, "tool") {
                let t = ctx.tools.iter().find(|x| x.name.eq_ignore_ascii_case(t) || x.name.to_lowercase().contains(&t.to_lowercase())).ok_or("no such cut chart entry (see list_library)")?;
                op.tool = t.clone();
            }
            if let Some(v) = s(p, "name") {
                op.name = v.into();
            }
            if let Some(v) = p.get("enabled").and_then(|v| v.as_bool()) {
                op.enabled = v;
            }
            if let Some(v) = s(p, "side") {
                op.side = match v {
                    "outside" => CutSide::Outside,
                    "inside" => CutSide::Inside,
                    "online" | "on_line" | "on" => CutSide::OnLine,
                    _ => CutSide::Auto,
                };
            }
            let lead = |v: &str| match v {
                "none" => LeadKind::None,
                "line" => LeadKind::Line,
                _ => LeadKind::Arc,
            };
            if let Some(v) = s(p, "lead_in") {
                op.lead_in.kind = lead(v);
            }
            if let Some(v) = s(p, "lead_out") {
                op.lead_out.kind = lead(v);
            }
            if let Some(v) = num(p, "lead_in_length") {
                op.lead_in.length = mm(v);
            }
            if let Some(v) = num(p, "lead_out_length") {
                op.lead_out.length = mm(v);
            }
            if let Some(v) = num(p, "overcut") {
                op.overcut = mm(v);
            }
            if let Some(v) = num(p, "kerf") {
                op.tool.kerf = mm(v);
            }
            if let Some(v) = num(p, "feed") {
                op.tool.feed = mm(v);
            }
            if let Some(v) = num(p, "amps") {
                op.tool.amps = v;
            }
            if let Some(v) = num(p, "pierce_height") {
                op.tool.pierce_height = mm(v);
            }
            if let Some(v) = num(p, "cut_height") {
                op.tool.cut_height = mm(v);
            }
            if let Some(v) = num(p, "pierce_delay") {
                op.tool.pierce_delay = v;
            }
            if let Some(v) = p.get("thc").and_then(|v| v.as_bool()) {
                op.tool.thc = v;
            }
            if let Some(v) = num(p, "tabs") {
                op.tabs = v.max(0.0) as u32;
            }
            if let Some(v) = num(p, "tab_width") {
                op.tab_width = mm(v);
            }
            if let Some(v) = p.get("common_line").and_then(|v| v.as_bool()) {
                op.common_line = v;
            }
            if let Some(v) = num(p, "tab_max_size") {
                op.tab_max_size = mm(v).max(0.0);
            }
            if let Some(v) = p.get("corner_lock").and_then(|v| v.as_bool()) {
                op.corner_lock = v;
            }
            if let Some(v) = num(p, "corner_lock_angle") {
                op.corner_lock_angle = v.clamp(1.0, 179.0);
            }
            if let Some(v) = num(p, "corner_lock_dist") {
                op.corner_lock_dist = mm(v).max(0.0);
            }
            if let Some(v) = num(p, "corner_lock_radius") {
                op.corner_lock_radius = mm(v).max(0.0);
            }
            if let Some(v) = s(p, "order") {
                op.order = match v {
                    "nearest" => cam::CutOrder::Nearest,
                    "left_to_right" => cam::CutOrder::LeftToRight,
                    "bottom_to_top" => cam::CutOrder::BottomToTop,
                    _ => cam::CutOrder::Optimized,
                };
            }
            if let Some(v) = p.get("ihs").and_then(|v| v.as_bool()) {
                op.tool.ihs = v;
            }
            if let Some(l) = layer_ids {
                op.layers = l;
            }
            if let Some(rules) = p.get("hole_rules").and_then(|v| v.as_array()) {
                let mut out = vec![];
                for r in rules {
                    let mut rule: cam::HoleRule = serde_json::from_value(r.clone()).map_err(|e| format!("hole_rules: {e} (fields: name, enabled, limit, unit Length|Kerf|Thickness, action Normal|Undersize|BestEffort|OnLine|Mark|Skip, feed_pct, thc_off, center_pierce, lead_out, circles_only, undersize_d)"))?;
                    if rule.unit == cam::SizeUnit::Length {
                        rule.limit = mm(rule.limit);
                    }
                    if r.get("undersize_d").is_some() {
                        rule.undersize_d = mm(rule.undersize_d);
                    }
                    if rule.action == cam::HoleAction::Undersize {
                        rule.circles_only = true;
                    }
                    out.push(rule);
                }
                op.hole_rules = out;
            }
            crate::cam::sanitize_operation(&mut doc.operations[idx]);
            let o = doc.operations[idx].clone();
            Ok(op_json(doc, idx, &o))
        }
        "remove_operation" => {
            let i = p.get("index").and_then(|v| v.as_u64()).ok_or("missing index")? as usize;
            if i >= doc.operations.len() {
                return Err("index out of range".into());
            }
            doc.operations.remove(i);
            Ok(json!({"ok": true}))
        }
        "list_library" => Ok(json!({
            "machines": ctx.machines.iter().map(|m| json!({"name": m.name, "post": m.post, "bed": [round(u.from_mm(m.bed_w)), round(u.from_mm(m.bed_h))], "has_z": m.has_z, "thc": m.has_thc})).collect::<Vec<_>>(),
            "posts": ctx.posts.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
            "cut_chart": ctx.tools.iter().map(|t| json!({"name": t.name, "amps": t.amps, "kerf": round(u.from_mm(t.kerf)), "feed": round(u.from_mm(t.feed))})).collect::<Vec<_>>(),
        })),
        "set_machine" => {
            let n = crate::library::current_name(s(p, "name").ok_or("missing name")?);
            let m = ctx.machines.iter().find(|m| m.name.eq_ignore_ascii_case(n) || m.name.to_lowercase().contains(&n.to_lowercase())).ok_or("no such machine")?;
            doc.machine = m.name.clone();
            Ok(json!({"machine": m.name}))
        }
        "list_parts" => {
            let dir = ctx.config_dir.as_ref().ok_or("no library folder")?;
            let parts = crate::library::load_parts(dir);
            Ok(json!(parts.iter().map(|p| json!({"name": p.name, "w": round(u.from_mm(p.size().x)), "h": round(u.from_mm(p.size().y)), "loops": p.contours.len()})).collect::<Vec<_>>()))
        }
        "insert_part" => {
            let dir = ctx.config_dir.as_ref().ok_or("no library folder")?;
            let name = s(p, "name").ok_or("missing name")?;
            let parts = crate::library::load_parts(dir);
            let part = parts.iter().find(|x| x.name.eq_ignore_ascii_case(name)).ok_or("no such part (see list_parts)")?;
            let at = v2(num(p, "x").map(mm).unwrap_or(12.7), num(p, "y").map(mm).unwrap_or(12.7));
            let layer = layer_for(doc, p);
            let g = doc.add_group(&part.name);
            let xf = Xform::translate(at);
            let mut ids = vec![];
            for c in &part.contours {
                let id = doc.add_entity(layer, vec![c.transformed(&xf)], None);
                doc.entity_mut(id).unwrap().group = Some(g);
                ids.push(id);
            }
            Ok(json!({"ids": ids, "bbox": bbox_json(u, &doc.bbox_of(&ids))}))
        }
        "save_part" => {
            let dir = ctx.config_dir.as_ref().ok_or("no library folder")?;
            let name = s(p, "name").ok_or("missing name")?;
            let ids = ids(doc, p);
            let ents: Vec<_> = doc.entities.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
            if ents.is_empty() {
                return Err("no shapes".into());
            }
            let part = crate::library::LibraryPart::from_entities(name, &ents);
            let path = crate::library::save_part(dir, &part)?;
            Ok(json!({"saved": path}))
        }
        "sketch_from_shapes" => {
            let ids = ids(doc, p);
            let ents: Vec<_> = doc.entities.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
            if ents.is_empty() {
                return Err("no shapes".into());
            }
            let cs: Vec<Contour> = ents.iter().flat_map(|e| e.contours.clone()).collect();
            let mut sk = crate::sketch::Sketch::from_contours(&cs);
            sk.solve(None);
            doc.remove_entities(&ids);
            let contours = sk.contours();
            let id = doc.add_entity(ents[0].layer, contours, Some(Prim::Sketch(sk)));
            let info = sketch_info(doc, id, u)?;
            Ok(json!({"id": id, "sketch": info}))
        }
        "sketch_info" => {
            let id = p.get("id").and_then(|v| v.as_u64()).ok_or("missing id")?;
            sketch_info(doc, id, u)
        }
        "sketch_edit" => {
            let id = p.get("id").and_then(|v| v.as_u64()).ok_or("missing id")?;
            let e = doc.entity_mut(id).ok_or("no such shape")?;
            let Some(Prim::Sketch(sk)) = &mut e.prim else { return Err("not a sketch (use sketch_from_shapes)".into()) };
            let curves: Vec<usize> = p.get("curves").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64()).map(|x| x as usize).collect()).unwrap_or_default();
            let new = match s(p, "op").ok_or("missing op")? {
                "fillet" => {
                    let pt = p.get("point").and_then(|v| v.as_u64()).ok_or("missing point")? as usize;
                    vec![sk.fillet_point(pt, mm(num(p, "radius").ok_or("missing radius")?))?]
                }
                "mirror" => sk.mirror(&curves, p.get("axis").and_then(|v| v.as_u64()).ok_or("missing axis")? as usize)?,
                "offset" => sk.offset_curves(&curves, mm(num(p, "distance").ok_or("missing distance")?))?,
                o => return Err(format!("unknown op {o}")),
            };
            let r = sk.solve(None);
            e.contours = sk.contours();
            Ok(json!({"new_curves": new, "dof": r.dof, "converged": r.converged}))
        }
        "sketch_constrain" | "sketch_set_dimension" => {
            use crate::sketch::Constraint as K;
            let id = p.get("id").and_then(|v| v.as_u64()).ok_or("missing id")?;
            let e = doc.entity_mut(id).ok_or("no such shape")?;
            let Some(Prim::Sketch(sk)) = &mut e.prim else { return Err("not a sketch (use sketch_from_shapes)".into()) };
            let before = sk.clone();
            let gi = |k: &str| p.get(k).and_then(|v| v.as_u64()).map(|v| v as usize);
            let val = num(p, "value");
            if method == "sketch_set_dimension" {
                let idx = gi("index").ok_or("missing index")?;
                let k = sk.constraints.get_mut(idx).ok_or("no such constraint")?;
                let v = val.ok_or("missing value")?;
                k.set_value(if k.is_angle() { v } else { mm(v) });
            } else {
                let kind = s(p, "kind").ok_or("missing kind")?;
                let (a, b) = (gi("a").or(gi("point")).or(gi("curve")), gi("b").or(gi("curve")));
                let need = |o: Option<usize>| o.ok_or_else(|| format!("{kind} needs more arguments"));
                let lenv = || val.map(mm).ok_or("missing value");
                let k = match kind {
                    "horizontal" => K::Horizontal(need(a)?),
                    "vertical" => K::Vertical(need(a)?),
                    "parallel" => K::Parallel(need(a)?, need(b)?),
                    "perpendicular" => K::Perpendicular(need(a)?, need(b)?),
                    "equal" => K::Equal(need(a)?, need(b)?),
                    "tangent" => K::Tangent(need(a)?, need(b)?),
                    "coincident" => K::Coincident(need(a)?, need(b)?),
                    "point_on_curve" => K::PointOnCurve(need(gi("point"))?, need(gi("curve"))?),
                    "midpoint" => K::Midpoint(need(gi("point"))?, need(gi("curve"))?),
                    "distance" => K::Distance(need(a)?, need(b)?, lenv()?),
                    "hdistance" => K::HDistance(need(a)?, need(b)?, lenv()?),
                    "vdistance" => K::VDistance(need(a)?, need(b)?, lenv()?),
                    "length" => K::Length(need(a)?, lenv()?),
                    "radius" => K::Radius(need(a)?, lenv()?),
                    "angle" => K::Angle(need(a)?, need(b)?, val.ok_or("missing value")?),
                    "concentric" => K::Concentric(need(a)?, need(b)?),
                    "collinear" => K::Collinear(need(a)?, need(b)?),
                    "diameter" => K::Diameter(need(a)?, lenv()?),
                    "point_line_distance" => K::PointLineDistance(need(gi("point"))?, need(gi("curve"))?, lenv()?),
                    "line_distance" => K::LineDistance(need(a)?, need(b)?, lenv()?),
                    "symmetric" => K::Symmetric(need(a)?, need(b)?, need(gi("curve"))?),
                    "construction" => {
                        let ci = need(gi("curve").or(a))?;
                        if ci >= sk.curves.len() {
                            return Err("no such curve".into());
                        }
                        if let Some(i) = sk.construction.iter().position(|&x| x == ci) {
                            sk.construction.remove(i);
                        } else {
                            sk.construction.push(ci);
                        }
                        let r = sk.solve(None);
                        e.contours = sk.contours();
                        return Ok(json!({"dof": r.dof, "construction": sk.construction}));
                    }
                    "fix" => {
                        let pi = need(a)?;
                        sk.points.get_mut(pi).ok_or("no such point")?.fixed = true;
                        let r = sk.solve(None);
                        e.contours = sk.contours();
                        return Ok(json!({"dof": r.dof}));
                    }
                    other => return Err(format!("unknown constraint kind '{other}'")),
                };
                let np = sk.points.len();
                let nc = sk.curves.len();
                let ok_idx = match k {
                    K::Coincident(x, y) | K::Distance(x, y, _) | K::HDistance(x, y, _) | K::VDistance(x, y, _) => x < np && y < np,
                    K::PointOnCurve(x, y) | K::Midpoint(x, y) | K::PointLineDistance(x, y, _) => x < np && y < nc,
                    K::Symmetric(x, y, c) => x < np && y < np && c < nc,
                    _ => k.curves().iter().all(|&c| c < nc),
                };
                if !ok_idx {
                    return Err("point/curve index out of range (see sketch_info)".into());
                }
                sk.constraints.push(k);
            }
            let mut r = sk.solve(None);
            if !r.converged {
                *sk = before;
                return Err("conflicts with the existing constraints — not applied".into());
            }
            // Coincident points become one point, as in the app, so the outline stays closed.
            if method == "sketch_constrain"
                && let Some(&K::Coincident(x, y)) = sk.constraints.last()
            {
                sk.constraints.pop();
                if let Err(e) = sk.merge_points(x, y) {
                    *sk = before;
                    return Err(e);
                }
                r = sk.solve(None);
                if !r.converged {
                    *sk = before;
                    return Err("conflicts with the existing constraints — not applied".into());
                }
            }
            e.contours = sk.contours();
            Ok(json!({"dof": r.dof, "fully_constrained": r.dof == 0}))
        }
        "toolpath" => {
            let tp = cam::generate(doc);
            let m = machine_of(doc, ctx).ok_or("no machine")?;
            let st = tp.stats(doc, m.rapid, m.touch_off_time());
            Ok(json!({
                "cuts": tp.cuts.len(),
                "pierces": st.pierces,
                "outer": tp.cuts.iter().filter(|c| c.kind == cam::CutKind::Outer).count(),
                "holes": tp.cuts.iter().filter(|c| c.kind == cam::CutKind::Hole).count(),
                "open": tp.cuts.iter().filter(|c| c.kind == cam::CutKind::Open).count(),
                "cut_length": round(u.from_mm(st.cut_length)),
                "rapid_length": round(u.from_mm(st.rapid_length)),
                "estimated_time": crate::util::fmt_duration(st.seconds),
                "warnings": tp.warnings,
                "notes": tp.notes,
                "adjusted": tp.adjusted.iter().map(|a| json!({"id": a.entity, "what": a.kind.describe(), "size": round(u.from_mm(a.size)), "group": a.group})).collect::<Vec<_>>(),
                "small_holes": tp.holes.iter().map(|h| json!({"id": h.entity, "size": round(u.from_mm(h.size)), "round": h.round, "group": h.group, "action": h.action.label(), "cut_d": h.cut_d.map(|d| round(u.from_mm(d)))})).collect::<Vec<_>>(),
                "hole_groups": tp.groups.iter().map(|g| json!({"group": g.0, "action": g.1.label(), "feed_pct": g.2, "holes": g.3})).collect::<Vec<_>>(),
            }))
        }
        "post_gcode" => {
            let tp = cam::generate(doc);
            if tp.cuts.is_empty() {
                return Err("nothing to cut".into());
            }
            let m = machine_of(doc, ctx).ok_or("no machine")?;
            let post = ctx.posts.iter().find(|x| x.name == m.post).or(ctx.posts.first()).ok_or("no post")?;
            // The same checks as the app's "Before you save": anything that would hit the table
            // or wreck the torch refuses; warnings are returned with the program.
            let findings = crate::check::job_check(doc, &tp, Some(m), ctx.tools);
            let blocks: Vec<&str> = findings.iter().filter(|f| f.level == crate::check::Level::Block).map(|f| f.msg.as_str()).collect();
            if !blocks.is_empty() && !p.get("force").and_then(|v| v.as_bool()).unwrap_or(false) {
                return Err(format!("not posted, this program would be unsafe: {} (fix it, or pass force: true only if you're sure)", blocks.join(" · ")));
            }
            let warnings: Vec<&str> = findings.iter().filter(|f| f.level == crate::check::Level::Warn).map(|f| f.msg.as_str()).collect();
            let path = s(p, "path");
            let fname = path.and_then(|x| std::path::Path::new(x).file_stem().map(|s| s.to_string_lossy().to_string())).unwrap_or_else(|| "program".into());
            let dry = p.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
            if doc.sheet_count > 1 {
                // One program per sheet, each in that sheet's own coordinates.
                let mut files = vec![];
                for (k, t) in tp.split_sheets(doc).iter().enumerate() {
                    if t.cuts.is_empty() {
                        continue;
                    }
                    let name = format!("{fname}-sheet{}", k + 1);
                    let mut g = post.run(&crate::post::PostInput { doc, toolpath: t, machine: m, filename: &name });
                    if dry {
                        g = crate::post::dry_run(&g);
                    }
                    let written = match path {
                        Some(pth) => {
                            let pp = std::path::Path::new(pth);
                            let ext = pp.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| post.extension.clone());
                            let target = pp.with_file_name(format!("{name}.{ext}"));
                            write_out(&target, &gcode_exts(&post.extension), &g)?;
                            Some(target.display().to_string())
                        }
                        None => None,
                    };
                    files.push(json!({"sheet": k + 1, "cuts": t.cuts.len(), "lines": g.lines().count(), "written": written}));
                }
                return Ok(json!({"post": post.name, "sheets": files, "warnings": warnings}));
            }
            let mut g = post.run(&crate::post::PostInput { doc, toolpath: &tp, machine: m, filename: &fname });
            if dry {
                g = crate::post::dry_run(&g);
            }
            if let Some(path) = path {
                write_out(std::path::Path::new(path), &gcode_exts(&post.extension), &g)?;
            }
            let max = p.get("max_lines").and_then(|v| v.as_u64()).unwrap_or(40) as usize;
            Ok(json!({"lines": g.lines().count(), "written": path, "post": post.name, "warnings": warnings, "head": g.lines().take(max).collect::<Vec<_>>().join("\n"), "tail": g.lines().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")}))
        }
        "twin_check" => {
            let tp = cam::generate(doc);
            if tp.cuts.is_empty() {
                return Err("nothing to cut".into());
            }
            let m = machine_of(doc, ctx).ok_or("no machine")?;
            let post = ctx.posts.iter().find(|x| x.name == m.post).or(ctx.posts.first()).ok_or("no post")?;
            let progs = if doc.sheet_count > 1 { tp.split_sheets(doc) } else { vec![tp] };
            let mut out = vec![];
            for (k, t) in progs.iter().enumerate().filter(|(_, t)| !t.cuts.is_empty()) {
                let g = post.run(&crate::post::PostInput { doc, toolpath: t, machine: m, filename: "check" });
                let p = crate::sim::TwinParams { rapid_xy: m.rapid.max(100.0), rapid_z: (m.rapid * 0.25).max(600.0), float_travel: m.switch_offset.max(0.0), start_height: if m.has_z { m.safe_z.max(25.4) } else { 1.5 } };
                let tr = crate::sim::simulate(&g, &p);
                let pierce: Vec<f64> = tr.steps.iter().filter(|s| s.kind == crate::sim::StepKind::Dwell && s.torch).map(|s| s.a.z.max(0.0)).collect();
                let cut: Vec<f64> = tr.steps.iter().filter(|s| s.kind == crate::sim::StepKind::Feed && s.torch && s.xy_len() > 0.5).map(|s| s.a.z.max(0.0)).collect();
                let range = |v: &[f64]| if v.is_empty() { json!(null) } else { json!([round(u.from_mm(v.iter().cloned().fold(f64::INFINITY, f64::min))), round(u.from_mm(v.iter().cloned().fold(0.0, f64::max)))]) };
                out.push(json!({
                    "sheet": k + 1,
                    "seconds": (tr.total * 10.0).round() / 10.0,
                    "firings": tr.cuts,
                    "probes": tr.steps.iter().filter(|s| s.kind == crate::sim::StepKind::Probe).count(),
                    "pierce_height": range(&pierce),
                    "cut_height": range(&cut),
                    "problems": tr.warnings,
                }));
            }
            Ok(json!(out))
        }
        "design_check" => Ok(json!(design_check(doc, ctx))),
        "export" => {
            let path = s(p, "path").ok_or("missing path")?;
            let fmt = s(p, "format").map(|x| x.to_string()).unwrap_or_else(|| path.rsplit('.').next().unwrap_or("dxf").to_lowercase());
            match fmt.as_str() {
                "svg" => write_out(std::path::Path::new(path), &["svg"], crate::export::export_svg(doc))?,
                _ => write_out(std::path::Path::new(path), &["dxf"], crate::export::export_dxf(doc, u)?)?,
            }
            Ok(json!({"written": path}))
        }
        "save_project" => {
            let path = s(p, "path").ok_or("missing path")?;
            write_out(std::path::Path::new(path), &["sfg", "json"], doc.save_json())?;
            Ok(json!({"written": path}))
        }
        "open_project" => {
            // A project file, or the project itself as JSON text ("json").
            let text = match (s(p, "json"), s(p, "path")) {
                (Some(j), _) => j.to_string(),
                (None, Some(path)) => crate::util::read_text(std::path::Path::new(path)).map_err(|e| e.to_string())?,
                (None, None) => return Err("missing path (or json)".into()),
            };
            let d = Document::load_json(&text)?;
            *doc = d;
            Ok(json!({"shapes": doc.entities.len()}))
        }
        "job_sheet" => {
            let path = s(p, "path").ok_or("missing path")?;
            let title = s(p, "title").unwrap_or("SheetForge job");
            write_out(std::path::Path::new(path), &["html", "htm"], job_sheet_html(doc, ctx, title))?;
            Ok(json!({"written": path}))
        }
        "preview_svg" => {
            let path = s(p, "path").ok_or("missing path")?;
            let with_tp = p.get("toolpath").and_then(|v| v.as_bool()).unwrap_or(true);
            write_out(std::path::Path::new(path), &["svg"], preview_svg(doc, with_tp))?;
            Ok(json!({"written": path}))
        }
        other => Err(format!("unknown command '{other}'")),
    }
}

fn layer_for(doc: &mut Document, p: &Value) -> Id {
    match s(p, "layer") {
        Some(n) => doc.layer_named(n),
        None => doc.default_layer(),
    }
}

/// Where to put newly imported art: the sheet corner, or beside what's already there.
pub fn placement_for(doc: &Document, size: V2) -> V2 {
    let existing = doc.bbox();
    if existing.is_empty() {
        return v2(12.7, 12.7);
    }
    let right = v2(existing.max.x + 12.7, 12.7);
    if right.x + size.x <= doc.sheet.w {
        return right;
    }
    v2(12.7, existing.max.y + 12.7)
}

/// Put a stack's layers on the sheet: the top layer replaces the original art in place, each
/// layer below goes to the right of the one above. Returns ids per layer.
pub fn place_stack(doc: &mut Document, original: &[Id], layers: Vec<Vec<Contour>>, gap: f64) -> Vec<Vec<Id>> {
    let bb = doc.bbox_of(original);
    doc.remove_entities(original);
    let mut out = vec![];
    let mut x = bb.min.x;
    for (k, cs) in layers.into_iter().enumerate() {
        let lb = cs.iter().fold(BBox::EMPTY, |b, c| b.union(&c.bbox()));
        // Line the layers up on their own centres, laid out left to right.
        let shift = if k == 0 { V2::ZERO } else { v2(x - lb.min.x, 0.0) };
        x = lb.max.x + shift.x + gap;
        let layer = doc.layer_named(&if k == 0 { "Stack 1 (top)".to_string() } else { format!("Stack {}", k + 1) });
        let g = doc.add_group(&format!("Stack layer {}", k + 1));
        let mut ids = vec![];
        for c in cs {
            let id = doc.add_entity(layer, vec![c.transformed(&Xform::translate(shift))], None);
            doc.entity_mut(id).unwrap().group = Some(g);
            ids.push(id);
        }
        out.push(ids);
    }
    out
}

pub fn add_imported(doc: &mut Document, mut imp: crate::import::Imported, name: &str, place: bool) -> Vec<Id> {
    if place {
        let bb = imp.bbox();
        if !bb.is_empty() {
            let at = placement_for(doc, bb.size());
            imp.transform(&Xform::translate(at - bb.min));
        }
    }
    let g = doc.add_group(name);
    let single = imp.layers.len() == 1;
    let mut ids = vec![];
    for (lname, cs) in imp.layers {
        let layer = if single && (lname == "0" || lname == "SVG") { doc.default_layer() } else { doc.layer_named(&lname) };
        for c in cs {
            let id = doc.add_entity(layer, vec![c], None);
            doc.entity_mut(id).unwrap().group = Some(g);
            ids.push(id);
        }
    }
    ids
}

fn op_json(doc: &Document, i: usize, o: &Operation) -> Value {
    let u = doc.units;
    json!({
        "index": i, "name": o.name, "enabled": o.enabled, "side": format!("{:?}", o.side).to_lowercase(),
        "layers": o.layers.iter().filter_map(|l| doc.layer(*l).map(|x| x.name.clone())).collect::<Vec<_>>(),
        "tool": o.tool.name, "amps": o.tool.amps, "kerf": round(u.from_mm(o.tool.kerf)), "feed": round(u.from_mm(o.tool.feed)),
        "pierce_height": round(u.from_mm(o.tool.pierce_height)), "cut_height": round(u.from_mm(o.tool.cut_height)), "pierce_delay": o.tool.pierce_delay,
        "thc": o.tool.thc, "ihs": o.tool.ihs,
        "lead_in": format!("{:?}", o.lead_in.kind).to_lowercase(), "lead_in_length": round(u.from_mm(o.lead_in.length)),
        "lead_out": format!("{:?}", o.lead_out.kind).to_lowercase(), "lead_out_length": round(u.from_mm(o.lead_out.length)),
        "overcut": round(u.from_mm(o.overcut)),
        "tabs": o.tabs, "tab_width": round(u.from_mm(o.tab_width)), "common_line": o.common_line, "tab_max_size": round(u.from_mm(o.tab_max_size)), "corner_lock": o.corner_lock, "corner_lock_angle": o.corner_lock_angle, "corner_lock_dist": round(u.from_mm(o.corner_lock_dist)), "corner_lock_radius": round(u.from_mm(o.corner_lock_radius)), "order": format!("{:?}", o.order).to_lowercase(),
    })
}

pub fn design_check(doc: &Document, ctx: &ApiCtx) -> Vec<String> {
    let tp = cam::generate(doc);
    let f = crate::check::job_check(doc, &tp, machine_of(doc, ctx), ctx.tools);
    let mut out: Vec<String> = f
        .iter()
        .map(|f| {
            let tag = match f.level {
                crate::check::Level::Block => "UNSAFE",
                crate::check::Level::Warn => "warning",
                crate::check::Level::Info => "note",
            };
            if f.ids.is_empty() { format!("{tag}: {}", f.msg) } else { format!("{tag}: {} (ids {:?})", f.msg, f.ids.iter().take(20).collect::<Vec<_>>()) }
        })
        .collect();
    if !f.iter().any(|f| f.level >= crate::check::Level::Warn) {
        out.push("No problems found in the drawing (still test on scrap)".into());
    }
    out
}

fn sketch_info(doc: &Document, id: Id, u: Units) -> Result<Value, String> {
    let e = doc.entity(id).ok_or("no such shape")?;
    let Some(Prim::Sketch(sk)) = &e.prim else { return Err("not a sketch".into()) };
    let r = |v: f64| round(u.from_mm(v));
    Ok(json!({
        "points": sk.points.iter().enumerate().map(|(i, p)| json!({"i": i, "x": r(p.p.x), "y": r(p.p.y), "fixed": p.fixed})).collect::<Vec<_>>(),
        "curves": sk.curves.iter().enumerate().map(|(i, c)| match *c {
            crate::sketch::Curve::Line { a, b } => json!({"i": i, "type": "line", "a": a, "b": b, "length": r(sk.points[a].p.dist(sk.points[b].p))}),
            crate::sketch::Curve::Arc { c, a, b } => json!({"i": i, "type": "arc", "center": c, "a": a, "b": b, "radius": r(sk.points[a].p.dist(sk.points[c].p))}),
            crate::sketch::Curve::Circle { c, r: rad } => json!({"i": i, "type": "circle", "center": c, "radius": r(rad)}),
        }).collect::<Vec<_>>(),
        "constraints": sk.constraints.iter().enumerate().map(|(i, k)| json!({"index": i, "kind": k.label(), "value": k.value().map(|v| if k.is_angle() { v } else { r(v) })})).collect::<Vec<_>>(),
        "dof": sk.dof(),
    }))
}

/// Printable HTML job sheet.
pub fn job_sheet_html(doc: &Document, ctx: &ApiCtx, title: &str) -> String {
    use std::fmt::Write;
    let u = doc.units;
    let tp = cam::generate(doc);
    let m = machine_of(doc, ctx);
    let st = m.map(|m| tp.stats(doc, m.rapid, m.touch_off_time())).unwrap_or_default();
    let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut h = String::new();
    let _ = write!(
        h,
        r#"<!doctype html><html><head><meta charset="utf-8"><title>{t}</title><style>
body{{font-family:system-ui,sans-serif;margin:24px;color:#222}} h1{{margin:0 0 4px}} .sub{{color:#666;margin-bottom:16px}}
.grid{{display:grid;grid-template-columns:repeat(4,1fr);gap:12px;margin:16px 0}} .card{{border:1px solid #ddd;border-radius:8px;padding:10px}}
.card b{{display:block;font-size:20px}} table{{border-collapse:collapse;width:100%;margin-top:8px}} td,th{{border-bottom:1px solid #eee;padding:4px 8px;text-align:left}}
.pv{{background:#1d2129;border-radius:8px;padding:8px}} .pv svg{{width:100%;height:auto}} .warn{{color:#b05000}} @media print{{.pv{{break-inside:avoid}}}}
</style></head><body><h1>{t}</h1><div class="sub">{date} · {machine} · {mat} {thick} {us}</div>"#,
        t = esc(title),
        date = crate::util::now_string(),
        machine = esc(&doc.machine),
        mat = esc(&doc.sheet.material),
        thick = u.fmt(doc.sheet.thickness),
        us = u.suffix()
    );
    let _ = write!(
        h,
        r#"<div class="grid"><div class="card">Est. time<b>{}</b></div><div class="card">Pierces<b>{}</b></div><div class="card">Cut length<b>{} {}</b></div><div class="card">Sheet<b>{} × {} {}</b></div></div>"#,
        crate::util::fmt_duration(st.seconds),
        st.pierces,
        u.fmt(st.cut_length),
        u.suffix(),
        u.fmt(doc.sheet.w),
        u.fmt(doc.sheet.h),
        u.suffix()
    );
    let _ = write!(h, r#"<div class="pv">{}</div>"#, preview_svg(doc, true));
    h.push_str("<h2>Operations</h2><table><tr><th>#</th><th>Name</th><th>Side</th><th>Cut chart</th><th>Amps</th><th>Kerf</th><th>Feed</th><th>Pierce H / delay</th><th>Cut H</th><th>THC</th></tr>");
    for (i, o) in doc.operations.iter().enumerate().filter(|(_, o)| o.enabled) {
        let _ = write!(
            h,
            "<tr><td>{}</td><td>{}</td><td>{:?}</td><td>{}</td><td>{}</td><td>{}</td><td>{} {}</td><td>{} / {}s</td><td>{}</td><td>{}</td></tr>",
            i + 1,
            esc(&o.name),
            o.side,
            esc(&o.tool.name),
            o.tool.amps,
            u.fmt(o.tool.kerf),
            u.from_mm(o.tool.feed).round(),
            u.feed_suffix(),
            u.fmt(o.tool.pierce_height),
            o.tool.pierce_delay,
            u.fmt(o.tool.cut_height),
            if o.tool.thc { "on" } else { "off" }
        );
    }
    h.push_str("</table>");
    let checks = design_check(doc, ctx);
    h.push_str("<h2>Checks</h2><ul>");
    for c in checks {
        let _ = write!(h, "<li class=\"{}\">{}</li>", if c.starts_with("No problems") { "" } else { "warn" }, esc(&c));
    }
    h.push_str("</ul><p style=\"color:#888\">Generated by SheetForge. Test new programs on scrap first.</p></body></html>");
    h
}

/// Quick SVG render of the document and toolpath (for agents and reports).
pub fn preview_svg(doc: &Document, with_tp: bool) -> String {
    use std::fmt::Write;
    let n = doc.sheet_count.max(1);
    let mut bb = BBox::from_pts(V2::ZERO, doc.sheet_origin(n - 1) + v2(doc.sheet.w, doc.sheet.h));
    bb = bb.union(&doc.bbox()).expand(10.0);
    let h = bb.max.y;
    let mut s = String::new();
    let _ = writeln!(s, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" width="1000" style="background:#1d2129">"##, bb.min.x, h - bb.max.y, bb.w(), bb.h());
    for k in 0..n {
        let o = doc.sheet_origin(k);
        match &doc.sheet.outline {
            None => {
                let _ = writeln!(s, r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#2c3340" stroke="#56627a" stroke-width="0.5"/>"##, o.x, h - doc.sheet.h, doc.sheet.w, doc.sheet.h);
            }
            Some(c) => {
                let _ = writeln!(s, r##"<rect x="{}" y="{}" width="{}" height="{}" fill="#23272f" stroke="#3a4150" stroke-width="0.4"/>"##, o.x, h - doc.sheet.h, doc.sheet.w, doc.sheet.h);
                let _ = writeln!(s, r##"<path d="{}" fill="#2c3340" stroke="#56627a" stroke-width="0.5"/>"##, crate::export::contour_path(&c.transformed(&crate::geom::Xform::translate(o)), h, 0.0));
            }
        }
    }
    for e in &doc.entities {
        let [r, g, b] = doc.layer(e.layer).map(|l| l.color).unwrap_or([200, 200, 200]);
        for c in &e.contours {
            let _ = writeln!(s, r##"<path d="{}" fill="none" stroke="#{r:02x}{g:02x}{b:02x}" stroke-width="0.6"/>"##, crate::export::contour_path(c, h, 0.0));
        }
    }
    if with_tp {
        let tp = cam::generate(doc);
        let mut prev = V2::ZERO;
        for c in &tp.cuts {
            let _ = writeln!(s, r##"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="#5c6880" stroke-width="0.4" stroke-dasharray="3 3"/>"##, prev.x, h - prev.y, c.pierce.x, h - c.pierce.y);
            let mut d = format!("M{:.3} {:.3}", c.pierce.x, h - c.pierce.y);
            for seg in c.segs() {
                let mut pts = vec![];
                seg.flatten_into(0.1, &mut pts);
                for q in pts {
                    let _ = write!(d, " L{:.3} {:.3}", q.x, h - q.y);
                }
            }
            let col = match c.kind {
                cam::CutKind::Outer => "#d08770",
                cam::CutKind::Hole => "#ebcb8b",
                cam::CutKind::Open => "#b48ead",
            };
            let _ = writeln!(s, r##"<path d="{d}" fill="none" stroke="{col}" stroke-width="0.5"/>"##);
            let _ = writeln!(s, r##"<circle cx="{}" cy="{}" r="1.2" fill="none" stroke="#bf616a" stroke-width="0.4"/>"##, c.pierce.x, h - c.pierce.y);
            prev = c.end();
        }
    }
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_through_the_api() {
        let ctx = ApiCtx { fonts: None, config_dir: None, machines: &[], posts: &[], tools: &[] };
        let mut doc = Document::default();
        let layer = doc.layers[0].id;
        doc.add_entity(layer, vec![crate::Contour::rect(v2(0.0, 0.0), v2(50.0, 50.0))], None);
        doc.add_entity(layer, vec![crate::Contour::rect(v2(60.0, 0.0), v2(60.01, 0.01))], None);
        let r = execute(&mut doc, &ctx, "find_problems", &json!({})).unwrap();
        assert_eq!((r["count"].as_u64(), r["problems"][0]["kind"].as_str()), (Some(1), Some("Speck")), "{r}");
        assert_eq!(execute(&mut doc, &ctx, "fix_problems", &json!({"kind": "loop"})).unwrap()["fixed"], 0);
        let r = execute(&mut doc, &ctx, "fix_problems", &json!({})).unwrap();
        assert_eq!((r["fixed"].as_u64(), r["count"].as_u64(), doc.entities.len()), (Some(1), Some(0), 1), "{r}");
    }

    #[test]
    fn coincident_through_the_api_closes_the_outline() {
        use crate::sketch::Sketch;
        let machines = crate::library::builtin_machines();
        let posts = crate::post::builtin_posts();
        let tools = crate::library::builtin_tools();
        let ctx = ApiCtx { fonts: None, config_dir: None, machines: &machines, posts: &posts, tools: &tools };
        let mut doc = Document::default();
        let mut sk = Sketch::default();
        sk.add_line(crate::geom::v2(0.0, 0.0), crate::geom::v2(100.0, 0.0), 1e-6);
        sk.add_line(crate::geom::v2(100.0, 0.0), crate::geom::v2(50.0, 80.0), 1e-6);
        sk.add_line(crate::geom::v2(50.0, 81.0), crate::geom::v2(0.0, 0.0), 1e-6);
        let layer = doc.layers[0].id;
        let id = doc.add_entity(layer, sk.contours(), Some(crate::doc::Prim::Sketch(sk)));
        execute(&mut doc, &ctx, "sketch_constrain", &json!({"id": id, "kind": "coincident", "a": 2, "b": 3})).unwrap();
        let e = doc.entity(id).unwrap();
        let Some(crate::doc::Prim::Sketch(sk)) = &e.prim else { panic!() };
        assert_eq!((sk.points.len(), sk.constraints.len()), (3, 0));
        assert!(e.contours.len() == 1 && e.contours[0].closed);
        // The two ends of one line can't become one.
        assert!(execute(&mut doc, &ctx, "sketch_constrain", &json!({"id": id, "kind": "coincident", "a": 0, "b": 1})).is_err());
    }

    #[test]
    fn api_end_to_end() {
        let machines = crate::library::builtin_machines();
        let posts = crate::post::builtin_posts();
        let tools = crate::library::builtin_tools();
        let ctx = ApiCtx { fonts: None, config_dir: None, machines: &machines, posts: &posts, tools: &tools };
        let mut doc = Document::default();
        doc.machine = machines[0].name.clone();
        doc.operations.push(Operation::default());
        let r = execute(&mut doc, &ctx, "add_shape", &json!({"type": "rect", "x": 1, "y": 1, "w": 6, "h": 4, "radius": 0.5})).unwrap();
        assert!(r["id"].as_u64().is_some());
        execute(&mut doc, &ctx, "add_shape", &json!({"type": "circle", "x": 4, "y": 3, "d": 1})).unwrap();
        execute(&mut doc, &ctx, "generate_part", &json!({"kind": "flange", "x": 8, "y": 1})).unwrap();
        let tp = execute(&mut doc, &ctx, "toolpath", &json!({})).unwrap();
        assert_eq!(tp["holes"].as_u64().unwrap(), 8);
        let g = execute(&mut doc, &ctx, "post_gcode", &json!({})).unwrap();
        assert!(g["head"].as_str().unwrap().starts_with("(v1.6-sc)"));
        let n = execute(&mut doc, &ctx, "nest", &json!({})).unwrap();
        assert_eq!(n["unplaced"].as_u64().unwrap(), 0);
        for c in commands() {
            let _ = (c.schema)();
        }
    }
}
