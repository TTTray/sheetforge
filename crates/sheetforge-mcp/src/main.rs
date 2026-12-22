//! SheetForge MCP server (stdio, JSON-RPC 2.0).
//!
//! When the SheetForge app is running it listens on 127.0.0.1:27879 and every tool call is
//! forwarded there, so you watch the agent work in the live window. Otherwise the server keeps
//! its own document and works headless (renders previews with resvg).

use base64::Engine;
use serde_json::{Value, json};
use sheetforge_core::api::{self, ApiCtx};
use sheetforge_core::doc::Document;
use sheetforge_core::library::{self, Machine};
use sheetforge_core::post::Post;
use sheetforge_core::text::FontLib;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

const PORT: u16 = 27879;

fn port() -> u16 {
    std::env::var("SHEETFORGE_CONTROL_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}

fn config_dir() -> PathBuf {
    if let Ok(x) = std::env::var("SHEETFORGE_CONFIG") {
        return PathBuf::from(x);
    }
    #[cfg(windows)]
    if let Ok(a) = std::env::var("APPDATA") {
        return PathBuf::from(a).join("SheetForge");
    }
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(x).join("sheetforge");
    }
    std::env::var("HOME").map(|h| PathBuf::from(h).join(".config/sheetforge")).unwrap_or_else(|_| PathBuf::from("."))
}

struct Headless {
    doc: Document,
    machines: Vec<Machine>,
    posts: Vec<Post>,
    tools: Vec<sheetforge_core::cam::Tool>,
    fonts: Option<FontLib>,
}

impl Headless {
    fn new() -> Headless {
        let dir = config_dir();
        let mut posts = sheetforge_core::post::builtin_posts();
        if let Ok(rd) = std::fs::read_dir(dir.join("posts")) {
            for e in rd.flatten() {
                if let Ok(s) = std::fs::read_to_string(e.path())
                    && let Ok(p) = Post::from_toml(&s)
                {
                    posts.retain(|q| q.name != p.name);
                    posts.push(p);
                }
            }
        }
        let mut machines = std::fs::read_to_string(dir.join("machines.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(library::builtin_machines);
        library::correct_machines(&mut machines);
        let tools = std::fs::read_to_string(dir.join("tools.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(library::builtin_tools);
        let mut doc = Document::default();
        if let Some(m) = machines.first() {
            doc.machine = m.name.clone();
            (doc.sheet.w, doc.sheet.h) = m.start_sheet();
        }
        doc.operations.push(Default::default());
        Headless { doc, machines, posts, tools, fonts: None }
    }

    fn exec(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        let has_text = self.doc.entities.iter().any(|e| matches!(e.prim, Some(sheetforge_core::doc::Prim::Text(_))));
        let wants = matches!(method, "run_script" | "make_sign" | "make_monogram" | "text_on_path")
            || (method == "add_shape" && params.get("type").and_then(|t| t.as_str()) == Some("text"))
            // Moving or copying text rebuilds its letters.
            || (has_text && matches!(method, "transform" | "nest" | "array" | "duplicate" | "open_project"));
        if wants && self.fonts.is_none() {
            self.fonts = Some(FontLib::load());
        }
        let ctx = ApiCtx { fonts: self.fonts.as_ref(), config_dir: Some(config_dir()), machines: &self.machines, posts: &self.posts, tools: &self.tools };
        api::execute(&mut self.doc, &ctx, method, params)
    }

    fn render_png(&self, width: u32) -> Result<Vec<u8>, String> {
        let svg = api::preview_svg(&self.doc, true);
        let opt = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_data(svg.as_bytes(), &opt, &Default::default()).map_err(|e| e.to_string())?;
        let size = tree.size();
        let scale = width as f32 / size.width();
        let h = (size.height() * scale).ceil() as u32;
        let mut pm = resvg::tiny_skia::Pixmap::new(width, h.max(1)).ok_or("bad size")?;
        pm.fill(resvg::tiny_skia::Color::from_rgba8(29, 33, 41, 255));
        resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
        pm.encode_png().map_err(|e| e.to_string())
    }
}

/// Live connection to the running app.
struct Live {
    w: TcpStream,
    r: BufReader<TcpStream>,
    next: u64,
    /// The app's control-port secret (from <config>/control-token).
    token: String,
}

impl Live {
    fn connect() -> Option<Live> {
        let addr = ("127.0.0.1", port());
        let s = std::net::ToSocketAddrs::to_socket_addrs(&addr).ok()?.next()?;
        let w = TcpStream::connect_timeout(&s, Duration::from_millis(300)).ok()?;
        w.set_read_timeout(Some(Duration::from_secs(150))).ok()?;
        let r = BufReader::new(w.try_clone().ok()?);
        let token = sheetforge_core::control_auth::read_token(&config_dir())?;
        let mut l = Live { w, r, next: 1, token };
        // Authorise straight away: the app closes connections that stay silent, and a stale
        // token (the app restarted) shows up here rather than on the user's first real call.
        l.call("app_status", &json!({})).ok()?;
        Some(l)
    }
    /// Is the app still on the other end? (It may have been closed since the last call.)
    fn alive(&self) -> bool {
        if self.w.set_nonblocking(true).is_err() {
            return false;
        }
        let mut b = [0u8; 1];
        let ok = match self.w.peek(&mut b) {
            Ok(0) => false,
            Ok(_) => true,
            Err(e) => e.kind() == std::io::ErrorKind::WouldBlock,
        };
        let _ = self.w.set_nonblocking(false);
        ok
    }
    fn call(&mut self, method: &str, params: &Value) -> Result<Value, String> {
        self.call_raw(method, params).map_err(|e| match e {
            LiveErr::Gone(e) | LiveErr::App(e) => e,
        })
    }
    /// One request; tells a lost connection apart from the app saying no.
    fn call_raw(&mut self, method: &str, params: &Value) -> Result<Value, LiveErr> {
        self.next += 1;
        let msg = json!({"id": self.next, "method": method, "params": params, "token": self.token});
        writeln!(self.w, "{msg}").map_err(|e| LiveErr::Gone(e.to_string()))?;
        loop {
            let mut line = String::new();
            self.r.read_line(&mut line).map_err(|e| LiveErr::Gone(e.to_string()))?;
            if line.is_empty() {
                return Err(LiveErr::Gone("the app closed the connection".into()));
            }
            let v: Value = serde_json::from_str(&line).map_err(|e| LiveErr::Gone(e.to_string()))?;
            // A reply to an earlier request that timed out on our side: not ours, skip it.
            if v.get("id").and_then(|i| i.as_u64()).is_some_and(|i| i != self.next) {
                continue;
            }
            if let Some(e) = v.get("error") {
                return Err(LiveErr::App(e.as_str().map(|s| s.to_string()).unwrap_or_else(|| e.to_string())));
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

enum LiveErr {
    /// The connection is gone (the app was closed or crashed).
    Gone(String),
    /// The app answered with an error.
    App(String),
}

struct Server {
    headless: Headless,
    live: Option<Live>,
}

const APP_ONLY: &[(&str, &str)] = &[
    ("zoom_fit", "Zoom the app's view to fit the drawing."),
    ("select", "Select shapes in the app by id (ids: [..])."),
    ("get_selection", "Ids the user has selected in the app — use this when they say 'this' or 'the selected'."),
    ("undo", "Undo the last change in the app."),
    ("redo", "Redo in the app."),
    ("simulate", "Start the cut simulation in the app (play: bool, t: seconds)."),
    ("show_gcode", "Post and open the G-code window in the app."),
    ("open_file", "Open a file in the app like File ▸ Open: .sfg project, DXF/SVG import, image (opens the trace dialog), or .nc/.tap G-code (preview). path required."),
    ("view", "Toggle app view layers: metal (finished-part preview), toolpath, rapids, order (cut numbers) — booleans."),
    ("show_window", "Open (or close with open=false) one of the app's windows by name: script, nest, pattern, generator, machine, posts, cut_chart, kerf, array, offset, bridges, plate, corners, check, gcode, help."),
    ("ui_input", "Drive the app's UI like a person: events [{type:'click',x,y,button?,double?}, {type:'drag',x1,y1,x2,y2}, {type:'key',key:'R',ctrl?,shift?}, {type:'text',text}, {type:'move',x,y}, {type:'scroll',x,y,dy}]. Coordinates are window points as seen in screenshot."),
];

impl Server {
    fn live(&mut self) -> Option<&mut Live> {
        // A connection to an app that has since closed is dropped (and a new one tried), so
        // launch_app and app_status don't report a window that isn't there.
        if self.live.as_ref().is_some_and(|l| !l.alive()) {
            self.live = None;
        }
        if self.live.is_none() {
            self.live = Live::connect();
        }
        self.live.as_mut()
    }

    fn tools(&self) -> Vec<Value> {
        let mut v: Vec<Value> = api::commands().into_iter().map(|c| json!({"name": c.name, "description": c.description, "inputSchema": (c.schema)()})).collect();
        v.push(json!({"name": "screenshot", "description": "See the design: a PNG of the live app window, or a headless render of the drawing and toolpath when the app isn't running.", "inputSchema": {"type": "object", "properties": {"width": {"type": "integer"}}}}));
        v.push(json!({"name": "app_status", "description": "Is the SheetForge app running (live mode) or is this server headless? Also the open file and selection.", "inputSchema": {"type": "object", "properties": {}}}));
        v.push(json!({"name": "launch_app", "description": "Start the SheetForge desktop app so the user can watch; later calls then act on the live window. Pass open=path to open a file.", "inputSchema": {"type": "object", "properties": {"open": {"type": "string"}}}}));
        for (n, d) in APP_ONLY {
            v.push(json!({"name": n, "description": format!("{d} (needs the app running)"), "inputSchema": {"type": "object", "properties": {"ids": {"type": "array", "items": {"type": "integer"}}, "play": {"type": "boolean"}, "t": {"type": "number"}, "events": {"type": "array", "items": {"type": "object"}}, "name": {"type": "string"}, "open": {"type": "boolean"}, "path": {"type": "string"}, "metal": {"type": "boolean"}, "toolpath": {"type": "boolean"}, "rapids": {"type": "boolean"}, "order": {"type": "boolean"}}}}));
        }
        v
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Vec<Value>, String> {
        let text = |v: Value| vec![json!({"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()})];
        match name {
            "app_status" => {
                let r = match self.live() {
                    Some(l) => l.call("app_status", &json!({})).map(|mut v| {
                        v["mode"] = json!("live");
                        v
                    }),
                    None => Ok(json!({"mode": "headless", "shapes": self.headless.doc.entities.len(), "hint": "call launch_app to open the window"})),
                };
                r.map(text)
            }
            "launch_app" => {
                if self.live().is_some() {
                    return Ok(text(json!({"ok": true, "already_running": true})));
                }
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                let app = exe.with_file_name(if cfg!(windows) { "sheetforge.exe" } else { "sheetforge" });
                let mut cmd = std::process::Command::new(&app);
                cmd.arg("--control").arg(port().to_string());
                if let Some(o) = args.get("open").and_then(|v| v.as_str()) {
                    if !std::path::Path::new(o).is_file() {
                        return Err(format!("open: no such file: {o}"));
                    }
                    // `--`: the file can't be mistaken for an option.
                    cmd.arg("--").arg(o);
                }
                cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                cmd.spawn().map_err(|e| format!("could not start {}: {e}", app.display()))?;
                let opened = args.get("open").and_then(|v| v.as_str()).is_some();
                for _ in 0..50 {
                    std::thread::sleep(Duration::from_millis(200));
                    if self.live().is_some() {
                        // Hand the headless document over so nothing is lost (not when a file was
                        // opened: that's what the user asked to see).
                        let mut note = Value::Null;
                        if !opened && !self.headless.doc.entities.is_empty() {
                            let json_doc = self.headless.doc.save_json();
                            if let Some(l) = self.live() {
                                match l.call("open_project", &json!({"json": json_doc})) {
                                    Ok(_) => {
                                        let _ = l.call("zoom_fit", &json!({}));
                                        note = json!("the drawing made so far was moved into the app");
                                    }
                                    Err(e) => note = json!(format!("couldn't move the drawing made so far into the app: {e}")),
                                }
                            }
                        }
                        // From now on the app holds the drawing; the headless copy would only go stale.
                        let mut fresh = sheetforge_core::Document::default();
                        fresh.units = self.headless.doc.units;
                        fresh.machine = self.headless.doc.machine.clone();
                        fresh.sheet = self.headless.doc.sheet.clone();
                        fresh.operations = self.headless.doc.operations.clone();
                        self.headless.doc = fresh;
                        return Ok(text(json!({"ok": true, "note": note})));
                    }
                }
                Err("the app started but its control port didn't answer".into())
            }
            "screenshot" => {
                if let Some(l) = self.live() {
                    // A private folder with an unguessable name: another account on this computer
                    // can't plant a file or link where the picture will go.
                    let dir = std::env::temp_dir().join(format!("sheetforge-shot-{}", &sheetforge_core::control_auth::new_token()[..16]));
                    let mut db = std::fs::DirBuilder::new();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::DirBuilderExt;
                        db.mode(0o700);
                    }
                    db.create(&dir).map_err(|e| format!("couldn't make a temp folder: {e}"))?;
                    let path = dir.join("shot.png");
                    let res = l.call("screenshot", &json!({"path": path}));
                    let bytes = res.and_then(|_| std::fs::read(&path).map_err(|e| e.to_string()));
                    let _ = std::fs::remove_dir_all(&dir);
                    let bytes = bytes?;
                    return Ok(vec![json!({"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(bytes)})]);
                }
                let w = args.get("width").and_then(|v| v.as_u64()).unwrap_or(1000).clamp(200, 3000) as u32;
                let png = self.headless.render_png(w)?;
                Ok(vec![
                    json!({"type": "image", "mimeType": "image/png", "data": base64::engine::general_purpose::STANDARD.encode(png)}),
                    json!({"type": "text", "text": "Headless render: sheet (grey), shapes, cut paths (orange = outside, yellow = holes), rapids (dashed), pierces (red)."}),
                ])
            }
            n if APP_ONLY.iter().any(|(a, _)| *a == n) => match self.live() {
                Some(l) => l.call(n, args).map(text),
                None => Err("this needs the SheetForge app running — call launch_app first".into()),
            },
            n => {
                if let Some(l) = self.live() {
                    match l.call_raw(n, args) {
                        Ok(v) => return Ok(text(v)),
                        Err(LiveErr::App(e)) => return Err(e),
                        Err(LiveErr::Gone(e)) => {
                            // Never quietly redo it on another drawing: say what happened.
                            self.live = None;
                            return Err(format!("the SheetForge app went away during {n} ({e}); nothing was done. Call launch_app to reopen it, or call again to work without the app (on a new drawing)."));
                        }
                    }
                }
                self.headless.exec(n, args).map(text)
            }
        }
    }
}

fn main() {
    let mut server = Server { headless: Headless::new(), live: None };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut input = stdin.lock();
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match input.read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // A line that isn't valid UTF-8 is a bad message, not the end of the session.
        let line = String::from_utf8_lossy(&raw).to_string();
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            let _ = writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}}));
            let _ = out.flush();
            continue;
        };
        let Some(id) = msg.get("id").cloned() else { continue }; // notification
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => {
                let want = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18");
                let known = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
                let ver = if known.contains(&want) { want } else { "2025-06-18" };
                Ok(json!({
                    "protocolVersion": ver,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "sheetforge", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "SheetForge is a 2D CAD/CAM app for CNC plasma tables. Lengths are in the document's units (inches by default; see summary). Typical flow: summary → add_shape / import_file / generate_part / trace_image → transform or nest → set_operation (pick a cut chart with list_library) → toolpath → design_check → post_gcode(path). Use screenshot to look at the result. If the app is running, everything happens live in its window; launch_app opens it. Never claim a program is safe to cut: tell the user to test on scrap."
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": server.tools()})),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                match server.call(&name, &args) {
                    Ok(content) => Ok(json!({"content": content, "isError": false})),
                    Err(e) => Ok(json!({"content": [{"type": "text", "text": e}], "isError": true})),
                }
            }
            "resources/list" => Ok(json!({"resources": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            other => Err((-32601, format!("method not found: {other}"))),
        };
        let resp = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, m)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}}),
        };
        let _ = writeln!(out, "{resp}");
        let _ = out.flush();
    }
}
