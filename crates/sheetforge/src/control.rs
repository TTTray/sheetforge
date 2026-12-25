//! Local control port: newline-delimited JSON-RPC on 127.0.0.1 so the MCP server (or any script)
//! can drive the running app. Each request: `{"id": 1, "method": "add_shape", "params": {...}}`.

use crate::app::App;
use sheetforge_core::api;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const DEFAULT_PORT: u16 = 27879;

pub struct Request {
    pub method: String,
    pub params: Value,
    pub reply: Sender<Result<Value, String>>,
}

pub struct ControlServer {
    rx: Receiver<Request>,
}

/// Longest request line accepted (a whole drawing as JSON fits easily).
const MAX_LINE: u64 = 64 * 1024 * 1024;
/// Longest line before the client has shown the token: nobody gets to make the app read and
/// parse 64 MB without it.
const MAX_LINE_PRE_AUTH: u64 = 1024 * 1024;
/// Connections at once (the MCP server and a CAD add-in need one each).
const MAX_CONNECTIONS: usize = 16;

impl ControlServer {
    /// Listen on 127.0.0.1:`port`. A fresh random token is written to `<config>/control-token`
    /// (readable only by this user) and every request must carry it as `"token"`.
    pub fn start(port: u16, ctx: egui::Context) -> Result<ControlServer, String> {
        let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
        let token = sheetforge_core::control_auth::new_token();
        sheetforge_core::control_auth::write_token(&sheetforge_core::control_auth::default_config_dir(), &token).map_err(|e| format!("can't save the control token: {e}"))?;
        let (tx, rx) = channel::<Request>();
        let open = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                use std::sync::atomic::Ordering;
                if open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue; // dropped: closes the connection
                }
                open.fetch_add(1, Ordering::SeqCst);
                let (tx, ctx, token, open) = (tx.clone(), ctx.clone(), token.clone(), open.clone());
                std::thread::spawn(move || {
                    // Give the slot back however the connection ends (a panic included).
                    struct Slot(std::sync::Arc<std::sync::atomic::AtomicUsize>);
                    impl Drop for Slot {
                        fn drop(&mut self) {
                            self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    let _slot = Slot(open);
                    serve(stream, &tx, &ctx, &token);
                });
            }
        });
        Ok(ControlServer { rx })
    }
}

/// One client connection: JSON lines in, JSON lines out. Anything that isn't a well-formed,
/// authorised request (an HTTP request from a web page, a wrong token, a huge line) closes it.
fn serve(stream: std::net::TcpStream, tx: &Sender<Request>, ctx: &egui::Context, token: &str) {
    use std::io::Read;
    let Ok(read) = stream.try_clone() else { return };
    let mut w = stream;
    // Until it has sent one authorised request, a connection must keep sending (5 s silence
    // ends it) and finish within 20 seconds in all (a byte at a time doesn't stretch it): idle or
    // stalled connections can't hold the slots. Real clients send their request at once.
    let deadline = std::rc::Rc::new(std::cell::Cell::new(Some(web_time::Instant::now() + Duration::from_secs(20))));
    let _ = read.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(Deadline { inner: read, until: deadline.clone() });
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let limit = if deadline.get().is_some() { MAX_LINE_PRE_AUTH } else { MAX_LINE };
        match (&mut reader).take(limit + 1).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if buf.len() as u64 > limit {
            let _ = writeln!(w, "{}", json!({"id": null, "error": if limit == MAX_LINE { "request too long" } else { "request too long for a first request: send a small one (like app_status) first" }}));
            return;
        }
        let Ok(line) = std::str::from_utf8(&buf) else { return };
        if line.trim().is_empty() {
            continue;
        }
        // Check the token before building the whole request in memory.
        #[derive(serde::Deserialize)]
        struct Tok<'a> {
            #[serde(borrow, default)]
            token: Option<std::borrow::Cow<'a, str>>,
        }
        let Ok(t) = serde_json::from_str::<Tok>(line) else {
            let _ = writeln!(w, "{}", json!({"id": null, "error": "bad request"}));
            return;
        };
        if !sheetforge_core::control_auth::same(t.token.as_deref().unwrap_or(""), token) {
            let _ = writeln!(w, "{}", json!({"id": null, "error": "unauthorized: send the token from the control-token file in the SheetForge config folder"}));
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            let _ = writeln!(w, "{}", json!({"id": null, "error": "bad request"}));
            return;
        };
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        // Authorised: from now on the client may stay connected and idle (the MCP server keeps
        // one connection open).
        if deadline.get().is_some() {
            deadline.set(None);
            let _ = reader.get_ref().inner.set_read_timeout(None);
        }
        let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("").to_string();
        let params = v.get("params").cloned().unwrap_or(json!({}));
        let (rtx, rrx) = channel();
        let _ = tx.send(Request { method, params, reply: rtx });
        ctx.request_repaint();
        let r = rrx.recv_timeout(Duration::from_secs(120)).unwrap_or_else(|_| Err("still running: the app is busy with this request and will finish it, so don't send it again; check the result with summary or a screenshot".into()));
        let out = match r {
            Ok(r) => json!({"id": id, "result": r}),
            Err(e) => json!({"id": id, "error": e}),
        };
        if writeln!(w, "{out}").is_err() {
            return;
        }
    }
}

/// A reader that gives up after a deadline (checked on every read, so a trickle of bytes can't
/// keep it alive); `None` = no deadline.
struct Deadline<R> {
    inner: R,
    until: std::rc::Rc<std::cell::Cell<Option<web_time::Instant>>>,
}

impl<R: std::io::Read> std::io::Read for Deadline<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.until.get().is_some_and(|t| web_time::Instant::now() > t) {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no authorised request in time"));
        }
        self.inner.read(buf)
    }
}

/// Handle pending control requests on the UI thread.
pub fn pump(app: &mut App, ctx: &egui::Context) {
    let Some(server) = &app.control else { return };
    let reqs: Vec<Request> = server.rx.try_iter().collect();
    for req in reqs {
        let r = handle(app, ctx, &req);
        if let Some(r) = r {
            let _ = req.reply.send(r);
        }
    }
}

fn handle(app: &mut App, ctx: &egui::Context, req: &Request) -> Option<Result<Value, String>> {
    let p = &req.params;
    // The app's own commands are described in the same table as the rest: hold them to it.
    if let Some(c) = api::APP_COMMANDS.iter().find(|c| c.name == req.method)
        && let Err(e) = c.check(p)
    {
        return Some(Err(format!("{}: {e}", c.name)));
    }
    Some(match req.method.as_str() {
        "app_status" => Ok(json!({"app": "SheetForge", "version": env!("CARGO_PKG_VERSION"), "file": app.path.as_ref().map(|p| p.display().to_string()), "selection": app.sel, "tool": app.tool.label(), "dirty": app.dirty()})),
        "screenshot" => {
            // A .png only, and never a link; the default is a fresh name in the temp folder.
            let path = p.get("path").and_then(|v| v.as_str()).map(|s| s.to_string()).unwrap_or_else(|| {
                let n = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
                std::env::temp_dir().join(format!("sheetforge-screenshot-{}-{n}.png", std::process::id())).display().to_string()
            });
            if !path.to_lowercase().ends_with(".png") {
                return Some(Err("screenshot path must end in .png".into()));
            }
            if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_file()) {
                return Some(Err("screenshot path is a link or folder".into()));
            }
            let reply = req.reply.clone();
            ctx.request_screenshot(move |img| {
                let r = save_png(&img, &path).map(|_| json!({"path": path, "width": img.resolution()[0], "height": img.resolution()[1]}));
                let _ = reply.send(r);
            });
            ctx.request_repaint();
            return None;
        }
        "ui_input" => {
            match input_batches(p) {
                Ok(batches) => {
                    let n = batches.len();
                    app.input_queue.extend(batches);
                    app.input_waiter = Some((req.reply.clone(), 2));
                    ctx.request_repaint();
                    let _ = n;
                    return None;
                }
                Err(e) => Err(e),
            }
        }
        "open_file" => {
            let path = p.get("path").and_then(|v| v.as_str()).unwrap_or("");
            if !std::path::Path::new(path).exists() {
                Err(format!("no such file: {path}"))
            } else {
                if p.get("ask").and_then(|v| v.as_bool()).unwrap_or(false) {
                    app.open_path(std::path::Path::new(path));
                } else if !app.open_path_now(std::path::Path::new(path)) {
                    return Some(Err(app.status_msg.0.trim_start_matches("⚠ ").to_string()));
                }
                Ok(json!({"ok": true, "shapes": app.doc.entities.len(), "trace_dialog": app.dialogs.trace.is_some()}))
            }
        }
        "show_window" => {
            let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let d = &mut app.dialogs;
            let flag: Option<&mut bool> = match name {
                "script" => Some(&mut d.script_open),
                "nest" => Some(&mut d.nest_open),
                "pattern" => Some(&mut d.pattern_open),
                "generator" => Some(&mut d.generator_open),
                "machine" => Some(&mut d.machine_open),
                "posts" => Some(&mut d.post_open),
                "cut_chart" => Some(&mut d.tools_open),
                "tuning" | "kerf" => {
                    // (By its old name it opens where the kerf is measured.)
                    if name == "kerf" {
                        d.tune.step = crate::tuning_ui::Step::Test(sheetforge_core::tune::Test::Kerf);
                    }
                    Some(&mut d.tune.open)
                }
                "array" => Some(&mut d.array_open),
                "offset" => Some(&mut d.offset_open),
                "bridges" => Some(&mut d.bridge_open),
                "plate" => Some(&mut d.plate_open),
                "corners" => Some(&mut d.corner_open),
                "check" => Some(&mut d.check_open),
                "gcode" => Some(&mut d.gcode_open),
                "help" => Some(&mut d.help_open),
                _ => None,
            };
            match flag {
                Some(f) => {
                    *f = p.get("open").and_then(|v| v.as_bool()).unwrap_or(true);
                    if name == "check" {
                        app.dialogs.check_results = crate::dialogs::design_check(app);
                    }
                    if name == "gcode" {
                        app.dialogs.gcode_key = None;
                        app.dialogs.gcode_external = false;
                    }
                    Ok(json!({"ok": true}))
                }
                None => Err("unknown window; try script, nest, pattern, generator, machine, posts, cut_chart, tuning, array, offset, bridges, plate, corners, check, gcode, help".into()),
            }
        }
        "view" => {
            if let Some(b) = p.get("metal").and_then(|v| v.as_bool()) {
                app.show_metal = b;
            }
            if let Some(b) = p.get("toolpath").and_then(|v| v.as_bool()) {
                app.show_toolpath = b;
            }
            if let Some(b) = p.get("rapids").and_then(|v| v.as_bool()) {
                app.show_rapids = b;
            }
            if let Some(b) = p.get("order").and_then(|v| v.as_bool()) {
                app.show_order = b;
            }
            if let Some(b) = p.get("holes").and_then(|v| v.as_bool()) {
                app.show_holes = b;
                app.refresh_toolpath();
            }
            // Where the drawing's (or open sketch's) zero is on screen, and how big one unit is.
            let z = app.view.w2s(app.sketch_zero());
            Ok(json!({"metal": app.show_metal, "toolpath": app.show_toolpath, "zero": [z.x, z.y], "scale": app.view.scale * app.doc.units.scale()}))
        }
        "edit_sketch" => {
            // Open a sketch for editing (id), or close the open one (no id).
            match p.get("id").and_then(|v| v.as_u64()) {
                Some(id) => {
                    if app.sketch_of(id).is_none() {
                        return Some(Err("not a sketch".into()));
                    }
                    app.enter_sketch(id);
                    if let Some(sel) = p.get("select").and_then(|v| v.as_array()) {
                        // ["p3", "c1", …]: points and curves to select.
                        app.node.sel = sel
                            .iter()
                            .filter_map(|x| x.as_str())
                            .filter_map(|t| {
                                // "p3" / "c12": a letter, then a number (anything else is ignored).
                                let k = t.get(..1)?;
                                let n = t.get(1..)?;
                                let n: usize = n.parse().ok()?;
                                match k {
                                    "p" => Some(crate::sketch_ui::NodeRef::Pt(n)),
                                    "c" => Some(crate::sketch_ui::NodeRef::Cv(n)),
                                    _ => None,
                                }
                            })
                            .collect();
                    }
                    if let Some(op) = p.get("op").and_then(|v| v.as_str()) {
                        if let Some(r) = p.get("radius").and_then(|v| v.as_f64()) {
                            app.node.fillet_r = app.doc.units.to_mm(r);
                        }
                        if let Some(d) = p.get("distance").and_then(|v| v.as_f64()) {
                            app.node.offset_d = app.doc.units.to_mm(d);
                        }
                        app.sketch_op(op);
                    }
                }
                None => app.exit_sketch(),
            }
            Ok(json!({"editing": app.sketch_edit, "status": app.status_msg.0}))
        }
        "nodes" => {
            // Node editing: ids to open, select [[id, path, node, is_segment], …], an op to run.
            use crate::node_edit::{NRef, NodeOp};
            app.set_tool(crate::canvas::Tool::Points);
            if let Some(ids) = p.get("ids").and_then(|v| v.as_array()) {
                app.sel = ids.iter().filter_map(|v| v.as_u64()).filter(|id| app.doc.entity(*id).is_some()).collect();
            }
            if let Some(sel) = p.get("select").and_then(|v| v.as_array()) {
                app.nodes.sel = sel
                    .iter()
                    .filter_map(|r| Some(NRef { ent: r.get(0)?.as_u64()?, c: r.get(1)?.as_u64()? as usize, i: r.get(2)?.as_u64()? as usize, seg: r.get(3).and_then(|v| v.as_bool()).unwrap_or(false) }))
                    .collect();
                app.prune_node_sel();
            }
            if let Some(r) = p.get("radius").and_then(|v| v.as_f64()) {
                app.nodes.radius = app.doc.units.to_mm(r);
            }
            if p.get("problems").and_then(|v| v.as_bool()).unwrap_or(false) {
                app.start_problems();
            }
            if let Some(op) = p.get("op").and_then(|v| v.as_str()) {
                match NodeOp::from_name(op) {
                    Some(op) => app.node_op(op),
                    None => return Some(Err(format!("unknown node op \"{op}\""))),
                }
            }
            Ok(json!({"open": app.sel, "picked": app.nodes.sel.len(), "problems": app.nodes.problems.as_ref().map(|p| p.len()), "status": app.status_msg.0}))
        }
        "maker" => {
            // Open a maker window and optionally change its settings: window = sign | monogram | stack | text_on_curve | none.
            fn merge<T: serde::Serialize + serde::de::DeserializeOwned>(cur: &mut T, patch: Option<&Value>) -> Result<(), String> {
                let Some(Value::Object(patch)) = patch else { return Ok(()) };
                let mut v = serde_json::to_value(&*cur).map_err(|e| e.to_string())?;
                if let Value::Object(m) = &mut v {
                    for (k, x) in patch {
                        m.insert(k.clone(), x.clone());
                    }
                }
                *cur = serde_json::from_value(v).map_err(|e| e.to_string())?;
                Ok(())
            }
            app.ensure_fonts();
            let opts = p.get("opts");
            let m = &mut app.makers;
            let r = match p.get("window").and_then(|v| v.as_str()).unwrap_or("") {
                "sign" => {
                    m.sign_open = true;
                    m.sign.as_mut().map_or(Ok(()), |o| merge(o, opts))
                }
                "monogram" => {
                    m.mono_open = true;
                    m.mono.as_mut().map_or(Ok(()), |o| merge(o, opts))
                }
                "stack" => {
                    m.stack_open = true;
                    merge(&mut m.stack, opts)
                }
                "text_on_curve" => {
                    m.path_open = true;
                    m.path_text.as_mut().map_or(Ok(()), |o| merge(o, opts))
                }
                _ => {
                    m.sign_open = false;
                    m.mono_open = false;
                    m.stack_open = false;
                    m.path_open = false;
                    Ok(())
                }
            };
            app.makers.press = p.get("press").and_then(|v| v.as_bool()).unwrap_or(false);
            r.map(|_| json!({"ok": true, "note": "settings apply once the window has opened (one frame)"}))
        }
        "ribbon" => {
            use crate::app::Ribbon;
            let r = match p.get("tab").and_then(|v| v.as_str()).unwrap_or("").to_lowercase().as_str() {
                "draw" => Ribbon::Draw,
                "modify" => Ribbon::Modify,
                "cam" | "cut" => Ribbon::Cam,
                "sketch" => Ribbon::Sketch,
                "simulate" | "sim" => Ribbon::Simulate,
                _ => return Some(Err("tab: draw, sketch, modify, cam or simulate".into())),
            };
            app.set_ribbon(r);
            Ok(json!({"ok": true}))
        }
        "twin_play" => {
            // Optional: t (seconds) to jump to, play true/false, speed.
            if let Some(t) = p.get("t").and_then(|v| v.as_f64()) {
                app.twin.t = t.max(0.0);
            }
            if let Some(d) = p.get("step").and_then(|v| v.as_i64()) {
                app.twin_step_cut(d.signum() as i32);
            }
            if let Some(sp) = p.get("speed").and_then(|v| v.as_f64()) {
                app.twin.speed = sp.clamp(0.1, 1000.0);
            }
            if p.get("play").and_then(|v| v.as_bool()).is_some_and(|b| b != app.twin.playing) {
                app.twin_toggle_play();
            }
            Ok(json!({"t": app.twin.t, "playing": app.twin.playing}))
        }
        "twin_view" => {
            // The 3D camera: view (iso, top, front, side), then yaw / pitch (radians), dist (mm),
            // target [x, y, z] (mm), follow.
            use crate::twin::ViewPreset;
            match p.get("view").and_then(|v| v.as_str()) {
                None => {}
                Some("iso") => app.twin_set_view(ViewPreset::Iso),
                Some("top") => app.twin_set_view(ViewPreset::Top),
                Some("front") => app.twin_set_view(ViewPreset::Front),
                Some("side") => app.twin_set_view(ViewPreset::Side),
                Some(_) => return Some(Err("view: iso, top, front or side".into())),
            }
            let c = &mut app.twin.cam;
            for (k, v) in [("yaw", &mut c.yaw), ("pitch", &mut c.pitch), ("dist", &mut c.dist)] {
                if let Some(n) = p.get(k).and_then(|v| v.as_f64()).filter(|n| n.is_finite()) {
                    *v = n;
                    app.twin.fit = false;
                }
            }
            c.pitch = c.pitch.clamp(0.05, std::f64::consts::FRAC_PI_2 - 1e-4);
            c.dist = c.dist.clamp(80.0, 60000.0);
            if let Some(t) = p.get("target").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_f64()).collect::<Vec<_>>()).filter(|t| t.len() == 3) {
                c.target = sheetforge_core::sim::v3(t[0], t[1], t[2]);
                app.twin.fit = false;
            }
            if let Some(b) = p.get("follow").and_then(|v| v.as_bool()) {
                app.twin.follow = b;
            }
            Ok(json!({"ok": true}))
        }
        "twin_state" => {
            let c = app.twin.cam;
            Ok(json!({"yaw": c.yaw, "pitch": c.pitch, "dist": c.dist, "target": [c.target.x, c.target.y, c.target.z], "playing": app.twin.playing, "t": app.twin.t, "follow": app.twin.follow, "queued": app.input_queue.len()}))
        }
        "set_twin" => {
            // Digital twin of the current machine: frame, holder, torch (labels or enum names).
            use sheetforge_core::library::{FrameStyle, TorchHolder, TorchModel};
            let name = app.doc.machine.clone();
            let Some(m) = app.lib.machines.iter_mut().find(|m| m.name == name) else { return Some(Err("no current machine".into())) };
            // By part of its name; a name that fits nothing is said, not skipped.
            fn pick<T: Copy + std::fmt::Debug>(p: &Value, key: &str, all: &[T], label: fn(&T) -> &'static str) -> Result<Option<T>, String> {
                let Some(want) = p.get(key).and_then(|v| v.as_str()).map(str::to_lowercase) else { return Ok(None) };
                match all.iter().find(|x| format!("{x:?}").to_lowercase().contains(&want) || label(x).to_lowercase().contains(&want)) {
                    Some(x) => Ok(Some(*x)),
                    None => Err(format!("{key} must be one of {}", all.iter().map(label).collect::<Vec<_>>().join(", "))),
                }
            }
            let picks = pick(p, "frame", &FrameStyle::ALL, |x| x.label()).and_then(|f| Ok((f, pick(p, "holder", &TorchHolder::ALL, |x| x.label())?, pick(p, "torch", &TorchModel::ALL, |x| x.label())?)));
            let (frame, holder, torch) = match picks {
                Ok(x) => x,
                Err(e) => return Some(Err(e)),
            };
            m.twin.frame = frame.unwrap_or(m.twin.frame);
            m.twin.holder = holder.unwrap_or(m.twin.holder);
            if let Some(t) = torch {
                m.twin.set_torch(t);
            }
            let t = &mut m.twin;
            for (key, on) in [("detailed", &mut t.detailed), ("cable_tube", &mut t.cable_tube), ("laptop_stand", &mut t.laptop_stand), ("touchscreen", &mut t.touchscreen), ("torch_guard", &mut t.torch_guard), ("plasma_cutter", &mut t.plasma_cutter)] {
                if let Some(b) = p.get(key).and_then(|v| v.as_bool()) {
                    *on = b;
                }
            }
            Ok(json!({"frame": m.twin.frame.label(), "holder": m.twin.holder.label(), "torch": m.twin.torch.label()}))
        }
        "w2s" => {
            // Screen position (logical px) of drawing points in doc units: {"points": [[x, y], …]}.
            let u = app.doc.units;
            let pts: Vec<Value> = p
                .get("points")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|q| Some((q.get(0)?.as_f64()?, q.get(1)?.as_f64()?)))
                        .map(|(x, y)| {
                            let s = app.view.w2s(sheetforge_core::geom::v2(u.to_mm(x), u.to_mm(y)));
                            json!([s.x, s.y])
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({"screen": pts}))
        }
        "zoom_fit" => {
            app.zoom_extents();
            Ok(json!({"ok": true}))
        }
        "select" => {
            let v = &p["ids"];
            app.sel = v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64()).collect()).unwrap_or_else(|| v.as_u64().into_iter().collect());
            app.sel.retain(|id| app.doc.entity(*id).is_some());
            Ok(json!({"selected": app.sel.len()}))
        }
        "get_selection" => Ok(json!({"ids": app.sel})),
        "undo" => {
            app.do_undo();
            Ok(json!({"ok": true}))
        }
        "redo" => {
            app.do_redo();
            Ok(json!({"ok": true}))
        }
        "simulate" => {
            app.show_toolpath = true;
            app.refresh_toolpath();
            app.sim.active = true;
            app.sim.t = p.get("t").and_then(|v| v.as_f64()).unwrap_or(0.0);
            app.sim.playing = p.get("play").and_then(|v| v.as_bool()).unwrap_or(true);
            Ok(json!({"total_seconds": app.sim_plan.as_ref().map(|s| s.total)}))
        }
        "show_gcode" => app.show_gcode().map(|_| json!({"ok": true})),
        method => {
            let Some(c) = api::find(method) else { return Some(Err(format!("unknown command '{method}'"))) };
            if api::needs_fonts(&app.doc, method, p) {
                app.ensure_fonts();
            }
            // On a copy (cheap: shapes are shared until they change), so a command that fails
            // can't leave anything behind.
            let mut d = app.doc.clone();
            let fonts = app.fonts.clone();
            let r = api::execute(&mut d, &mut app.lib, fonts.as_deref(), method, p);
            let Ok(v) = &r else { return Some(r) };
            if c.effect == api::Effect::Replaces {
                // A whole new document: it gets its own file name (or none), so the user's
                // Ctrl+S can't write it over the file that was open, and Undo brings both back.
                let path = p.get("path").and_then(|v| v.as_str()).map(std::path::PathBuf::from);
                let saved = path.is_some() || d.entities.is_empty();
                app.replace_doc(d, path, saved);
                app.zoom_extents();
                app.status(format!("MCP: {method}"));
            } else if d != app.doc {
                let before = std::mem::replace(&mut app.doc, d);
                app.push_undo(before);
                if matches!(method, "import_file" | "trace_image" | "generate_part" | "nest") {
                    app.zoom_extents();
                }
                if let Some(ids) = v.get("ids").and_then(|x| x.as_array()) {
                    app.sel = ids.iter().filter_map(|x| x.as_u64()).collect();
                } else if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                    app.sel = vec![id];
                }
                app.sel.retain(|id| app.doc.entity(*id).is_some());
                app.status(format!("MCP: {method}"));
            }
            r
        }
    })
}

fn save_png(img: &egui::ColorImage, path: &str) -> Result<(), String> {
    let [w, h] = img.resolution();
    let mut buf = Vec::with_capacity(w * h * 4);
    for p in img.pixels() {
        buf.extend_from_slice(&p.to_array());
    }
    let mut png = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut png, &buf, w as u32, h as u32, image::ExtendedColorType::Rgba8, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    // Never through a link, even one put there after the request was checked.
    sheetforge_core::util::write_atomic(std::path::Path::new(path), png.get_ref()).map_err(|e| e.to_string())
}

/// Turn `{"events": [...]}` into per-frame batches of egui events.
/// Event kinds: move{x,y} · click{x,y,button?,double?} · drag{x1,y1,x2,y2,button?} ·
/// key{key, ctrl?, shift?, alt?} · text{text} · scroll{x,y,dy}. Coordinates are window points.
pub fn input_batches(p: &Value) -> Result<Vec<Vec<egui::Event>>, String> {
    use egui::{Event, Modifiers, PointerButton, pos2};
    let evs = p.get("events").and_then(|v| v.as_array()).ok_or("events: [...] required")?;
    let mut out: Vec<Vec<Event>> = vec![];
    let f = |e: &Value, k: &str| e.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let button = |e: &Value| match e.get("button").and_then(|v| v.as_str()) {
        Some("right") => PointerButton::Secondary,
        Some("middle") => PointerButton::Middle,
        _ => PointerButton::Primary,
    };
    let mods = |e: &Value| Modifiers {
        ctrl: e.get("ctrl").and_then(|v| v.as_bool()).unwrap_or(false),
        command: e.get("ctrl").and_then(|v| v.as_bool()).unwrap_or(false),
        shift: e.get("shift").and_then(|v| v.as_bool()).unwrap_or(false),
        alt: e.get("alt").and_then(|v| v.as_bool()).unwrap_or(false),
        ..Default::default()
    };
    for e in evs {
        let kind = e.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let m = mods(e);
        match kind {
            "move" => out.push(vec![Event::PointerMoved(pos2(f(e, "x"), f(e, "y")))]),
            "click" => {
                let pos = pos2(f(e, "x"), f(e, "y"));
                let b = button(e);
                let times = if e.get("double").and_then(|v| v.as_bool()).unwrap_or(false) { 2 } else { 1 };
                // Shift/Ctrl/Alt-clicks: egui reads held keys from ModifiersChanged, not the click.
                out.push(vec![Event::ModifiersChanged(m), Event::PointerMoved(pos)]);
                for _ in 0..times {
                    out.push(vec![Event::PointerButton { pos, button: b, pressed: true, modifiers: m }]);
                    out.push(vec![Event::PointerButton { pos, button: b, pressed: false, modifiers: m }]);
                }
                if !m.is_none() {
                    out.push(vec![Event::ModifiersChanged(Modifiers::NONE)]);
                }
            }
            // A button held down, or let go again: for what appears while it's held.
            "press" | "release" => {
                let pos = pos2(f(e, "x"), f(e, "y"));
                out.push(vec![Event::PointerMoved(pos)]);
                out.push(vec![Event::PointerButton { pos, button: button(e), pressed: kind == "press", modifiers: m }]);
            }
            "drag" => {
                let a = pos2(f(e, "x1"), f(e, "y1"));
                let z = pos2(f(e, "x2"), f(e, "y2"));
                let b = button(e);
                out.push(vec![Event::PointerMoved(a)]);
                out.push(vec![Event::PointerButton { pos: a, button: b, pressed: true, modifiers: m }]);
                for i in 1..=10 {
                    out.push(vec![Event::PointerMoved(a + (z - a) * (i as f32 / 10.0))]);
                }
                out.push(vec![Event::PointerButton { pos: z, button: b, pressed: false, modifiers: m }]);
            }
            "key" => {
                let name = e.get("key").and_then(|v| v.as_str()).ok_or("key needs key")?;
                let key = egui::Key::from_name(name).ok_or_else(|| format!("unknown key '{name}'"))?;
                out.push(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m }]);
                out.push(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: m }]);
            }
            "text" => out.push(vec![Event::Text(e.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string())]),
            "scroll" => out.push(vec![
                Event::PointerMoved(pos2(f(e, "x"), f(e, "y"))),
                Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, f(e, "dy")), source: egui::MouseWheelSource::Unknown, modifiers: m, phase: egui::TouchPhase::Move },
            ]),
            other => return Err(format!("unknown event type '{other}'")),
        }
    }
    Ok(out)
}
