//! Application state, layout (ribbon, side panels, status bar) and actions.

use crate::canvas::{ArcBy, CircleBy, Interaction, RectBy, SimPlan, Tool, View};
use crate::icons::{self, Icon};
use crate::theme;
use egui::RichText;
use sheetforge_core::cam::{self, Operation, Toolpath};
use sheetforge_core::control_auth::default_config_dir as config_dir;
use sheetforge_core::doc::{Document, Entity, Shared};
use sheetforge_core::edit;
use sheetforge_core::geom::{BBox, V2, Xform, v2};
use sheetforge_core::import::{self, GcodePreview, Imported};
use sheetforge_core::job::{self, Setup};
use sheetforge_core::library::{self, Library, Machine};
use sheetforge_core::text::{FontLib, TextSpec};
use sheetforge_core::{Id, Units};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

pub struct ToolOpts {
    pub sides: usize,
    pub star_points: usize,
    pub star_ratio: f64,
    pub slot_width: f64,
    pub corner_radius: f64,
    pub rect_by: RectBy,
    pub circle_by: CircleBy,
    pub arc_by: ArcBy,
    pub line_by: crate::canvas::LineBy,
    pub slot_by: crate::canvas::SlotBy,
    pub poly_by: crate::canvas::PolyBy,
    pub x_by: crate::canvas::XBy,
    /// Corners of a rounded rectangle (mm).
    pub round_r: f64,
    /// Exact size overrides (mm). 0 = follow the cursor.
    pub exact_a: f64,
    pub exact_b: f64,
    pub text: TextSpec,
}

impl Default for ToolOpts {
    fn default() -> Self {
        ToolOpts {
            sides: 6,
            star_points: 5,
            star_ratio: 0.45,
            slot_width: 0.5 * 25.4,
            corner_radius: 0.0,
            rect_by: Default::default(),
            circle_by: Default::default(),
            arc_by: Default::default(),
            line_by: Default::default(),
            slot_by: Default::default(),
            poly_by: Default::default(),
            x_by: Default::default(),
            round_r: 0.25 * 25.4,
            exact_a: 0.0,
            exact_b: 0.0,
            text: TextSpec::default(),
        }
    }
}

#[derive(Default)]
pub struct Sim {
    pub active: bool,
    pub playing: bool,
    pub t: f64,
    pub speed: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LeftTab {
    Objects,
    Operations,
    Parts,
}

/// Frame interval for animations (simulation playback): 30 fps.
pub const ANIM_FRAME: std::time::Duration = std::time::Duration::from_millis(33);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Ribbon {
    #[default]
    Draw,
    Sketch,
    Modify,
    Cam,
    Simulate,
}

/// One Undo/Redo step: the whole drawing, plus which file it belonged to when the step
/// replaced the document (New, Open, Recover), so Undo after Open also puts back the file name
/// and Save can't write the old drawing over the newly opened file.
pub struct UndoStep {
    pub doc: Document,
    file: Option<(Option<PathBuf>, Box<Document>)>,
}

/// Something that would throw away unsaved work, waiting for "Save changes?".
#[derive(Clone)]
pub enum Pending {
    New,
    Open(PathBuf),
    Quit,
    /// Close, and start this program (the version that was just installed).
    Restart(PathBuf),
}

pub struct App {
    /// The strip above the drawing says what to do, so the drawing itself needn't.
    pub hint_in_strip: bool,
    /// A phone or a narrow window: side panels lie over the drawing.
    pub small_screen: bool,
    /// Which side panels were open when the window last had room for them (left, right).
    wide_panels: (bool, bool),
    /// Waiting for the user to answer "Save changes?".
    pub pending: Option<Pending>,
    /// The user chose to quit (after saving or "Don't save"): let the window close.
    allow_close: bool,
    pub doc: Document,
    pub path: Option<PathBuf>,
    pub saved_doc: Document,
    pub undo: Vec<UndoStep>,
    pub redo: Vec<UndoStep>,
    /// Redo steps cleared by the last checkpoint (restored if that edit is rolled back).
    redo_stash: Vec<UndoStep>,
    /// Counts undo steps taken (to tell whether something already recorded one this frame).
    pub undo_serial: u64,
    pub last_checkpoint: (String, f64),
    pub sel: Vec<Id>,
    pub view: View,
    pub tool: Tool,
    pub tool_opts: ToolOpts,
    pub ix: Interaction,
    pub fonts: Option<Arc<FontLib>>,
    font_rx: Option<Receiver<FontLib>>,
    pub lib: Library,
    /// The machines and cut chart as last saved, to notice changes made in the windows.
    lib_saved: (Vec<Machine>, Vec<cam::Tool>),
    pub toolpath: Option<Toolpath>,
    /// What the current toolpath was made from (everything `cam::generate` and the sim read).
    tp_source: Option<TpSource>,
    pub tp_gen: u64,
    pub sim: Sim,
    /// The Simulate workspace (3D twin).
    pub twin: crate::twin::TwinState,
    /// The window title last set.
    window_title: String,
    pub sim_plan: Option<SimPlan>,
    pub show_toolpath: bool,
    pub show_rapids: bool,
    pub show_order: bool,
    /// Hole preview: ring every small hole with what will happen to it.
    pub show_holes: bool,
    pub show_problems: bool,
    pub show_metal: bool,
    pub metal: Option<crate::canvas::MetalCache>,
    pub snap_grid: bool,
    pub snap_points: bool,
    pub grid_size: f64,
    pub ctx_shift: bool,
    pub right_tab_focus: bool,
    pub left_tab: LeftTab,
    pub ribbon: Ribbon,
    pub selected_op: Option<usize>,
    pub status_msg: (String, f64),
    pub gcode_preview: Option<GcodePreview>,
    pub clipboard: edit::Clip,
    pub dialogs: crate::dialogs::Dialogs,
    /// Sign, monogram, stacked-layer and text-on-curve windows.
    pub makers: crate::makers_ui::MakersState,
    pub time: f64,
    pub control: Option<crate::control::ControlServer>,
    /// Synthetic input from the control port, one batch of events per frame.
    pub input_queue: std::collections::VecDeque<Vec<egui::Event>>,
    pub input_waiter: Option<(std::sync::mpsc::Sender<Result<serde_json::Value, String>>, u32)>,
    pub recent: Vec<String>,
    pub node: crate::sketch_ui::NodeState,
    pub sk: crate::sketch_screen::SkView,
    pub tm: crate::node_torchmate::TmView,
    /// Node editing of plain shapes (Modify tab).
    pub nodes: crate::node_edit::NodeEdit,
    /// The tab to go back to when the open sketch is finished.
    pub sketch_from: Ribbon,
    pub inbox: Option<PathBuf>,
    pub underlay_tex: Option<(String, egui::TextureHandle, [usize; 2])>,
    /// A reference picture that couldn't be loaded (not retried every frame).
    pub underlay_failed: Option<String>,
    inbox_seen: std::collections::HashMap<PathBuf, u64>,
    /// Inbox files that can't be moved out: left alone.
    inbox_stuck: std::collections::HashSet<PathBuf>,
    last_inbox_poll: f64,
    /// The inbox folder as the background watcher sees it.
    inbox_watch: std::sync::Arc<std::sync::Mutex<Option<PathBuf>>>,
    pub sketch_edit: Option<Id>,
    /// For starting file pickers (the browser's picker reports back through it).
    pub egui_ctx: egui::Context,
    /// Side panels shown (they fold away on small screens: phones, small tablets).
    pub show_left: bool,
    pub show_right: bool,
    /// Touch spacing has been applied.
    pub touch_styled: bool,
    pub layout_checked: bool,
    /// The sheet has been fitted to a canvas of its real size.
    pub first_fit: bool,
    last_autosave: f64,
    autosaved_doc: Option<Document>,
    /// This window's autosave file (None: nowhere to keep one).
    autosave: Option<crate::autosave::Slot>,
    saved_settings: Option<Settings>,
    pub update: crate::update::Updater,
    /// Unsaved work found from an earlier run, waiting for an answer.
    recover: Vec<crate::autosave::Leftover>,
}

#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq)]
struct Settings {
    recent: Vec<String>,
    machine: String,
    units: Option<Units>,
    snap_grid: bool,
    snap_points: Option<bool>,
    grid_size: Option<f64>,
    show_rapids: Option<bool>,
    show_order: bool,
    last_op: Option<Operation>,
    /// The sheet last worked on (so the remembered cut chart and the sheet agree next time).
    #[serde(default)]
    sheet_material: Option<String>,
    #[serde(default)]
    sheet_thickness: Option<f64>,
    /// How the current machine looks in the 3D view (torch, stand, cable tube, colours).
    #[serde(default)]
    twin: Option<library::TwinConfig>,
    #[serde(default)]
    inbox: Option<String>,
    #[serde(default)]
    inbox_off: bool,
    /// Test cuts in progress: they're read long after they're set up.
    #[serde(default)]
    tuning: Option<sheetforge_core::tune::Tuning>,
    #[serde(default)]
    update: crate::update::Memo,
}

/// Files dropped here (by the SolidCraft plugin, the Fusion add-in, a script or a shared folder)
/// are imported automatically. ~/SheetForge/Inbox unless changed.
pub fn default_inbox() -> PathBuf {
    if let Ok(x) = std::env::var("SHEETFORGE_INBOX") {
        return PathBuf::from(x);
    }
    let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("SheetForge").join("Inbox")
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, control_port: Option<u16>, open: Option<PathBuf>) -> App {
        theme::apply(&cc.egui_ctx);
        theme::install_fallback_fonts(&cc.egui_ctx);
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = cc.egui_ctx.clone();
        crate::files::spawn(move || {
            let f = FontLib::load();
            let _ = tx.send(f);
            ctx.request_repaint();
        });
        let lib = if crate::files::WEB {
            // No files in a browser: the library lives in its storage.
            cc.storage.and_then(|s| eframe::get_value::<Library>(s, "library")).filter(|l| !l.machines.is_empty()).map_or_else(Library::builtin, |mut l| {
                l.catch_up();
                l
            })
        } else {
            Library::load(&config_dir())
        };
        let mut doc = Document::default();
        if let Some(m) = lib.machines.first() {
            doc.machine = m.name.clone();
            (doc.sheet.w, doc.sheet.h) = m.start_sheet();
        }
        doc.operations.push(Operation::default());
        let control = control_port.and_then(|port| match crate::control::ControlServer::start(port, cc.egui_ctx.clone()) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("control server: {e}");
                None
            }
        });
        let mut app = App {
            pending: None,
            allow_close: false,
            saved_doc: doc.clone(),
            doc,
            path: None,
            undo: vec![],
            redo: vec![],
            redo_stash: vec![],
            undo_serial: 0,
            last_checkpoint: (String::new(), 0.0),
            sel: vec![],
            view: View::default(),
            tool: Tool::Select,
            tool_opts: ToolOpts::default(),
            ix: Interaction { touch: crate::files::finger_first(), ..Default::default() },
            fonts: None,
            font_rx: Some(rx),
            lib_saved: (lib.machines.clone(), lib.tools.clone()),
            lib,
            toolpath: None,
            tp_source: None,
            tp_gen: 0,
            sim: Sim { speed: 4.0, ..Default::default() },
            twin: Default::default(),
            window_title: String::new(),
            sim_plan: None,
            show_toolpath: true,
            show_rapids: true,
            show_order: false,
            show_holes: false,
            show_problems: true,
            show_metal: false,
            metal: None,
            snap_grid: false,
            snap_points: true,
            grid_size: 0.125 * 25.4,
            ctx_shift: false,
            right_tab_focus: false,
            left_tab: LeftTab::Objects,
            ribbon: Ribbon::Draw,
            selected_op: Some(0),
            status_msg: ("Welcome to SheetForge — import a DXF/SVG/image or start drawing".into(), 0.0),
            gcode_preview: None,
            clipboard: Default::default(),
            dialogs: Default::default(),
            makers: Default::default(),
            time: 0.0,
            control,
            input_queue: Default::default(),
            input_waiter: None,
            recent: vec![],
            sk: Default::default(),
            tm: Default::default(),
            node: Default::default(),
            nodes: Default::default(),
            sketch_from: Ribbon::Draw,
            inbox: Some(default_inbox()),
            underlay_tex: None,
            underlay_failed: None,
            inbox_seen: Default::default(),
            inbox_stuck: Default::default(),
            last_inbox_poll: 0.0,
            inbox_watch: Default::default(),
            sketch_edit: None,
            hint_in_strip: false,
            small_screen: false,
            wide_panels: (true, true),
            egui_ctx: cc.egui_ctx.clone(),
            show_left: true,
            show_right: true,
            touch_styled: false,
            layout_checked: false,
            first_fit: false,
            last_autosave: 0.0,
            autosaved_doc: None,
            autosave: crate::autosave::Slot::new(&config_dir()),
            saved_settings: None,
            update: Default::default(),
            recover: match cc.storage {
                Some(s) if crate::files::WEB => s.get_string("unsaved").and_then(|t| crate::autosave::from_text(&t)).into_iter().collect(),
                _ => crate::autosave::leftovers(&config_dir()),
            },
        };
        for p in app.lib.problems.clone() {
            app.error(p);
        }
        if let Some(st) = cc.storage.and_then(|s| eframe::get_value::<Settings>(s, "settings")) {
            app.recent = st.recent;
            let machine = library::current_name(&st.machine).to_string();
            if app.lib.machines.iter().any(|m| m.name == machine) {
                app.doc.machine = machine;
                if let (Some(t), Some(m)) = (st.twin, app.lib.machines.iter_mut().find(|m| m.name == app.doc.machine)) {
                    m.twin = t;
                }
                let m = app.machine();
                (app.doc.sheet.w, app.doc.sheet.h) = m.start_sheet();
            }
            if let Some(u) = st.units {
                app.doc.units = u;
            }
            app.snap_grid = st.snap_grid;
            app.snap_points = st.snap_points.unwrap_or(true);
            app.grid_size = st.grid_size.unwrap_or(app.grid_size);
            app.show_rapids = st.show_rapids.unwrap_or(true);
            app.show_order = st.show_order;
            if let Some(op) = st.last_op {
                app.doc.operations = vec![op];
            }
            if let Some(m) = st.sheet_material {
                app.doc.sheet.material = m;
            }
            if let Some(t) = st.sheet_thickness.filter(|t| t.is_finite() && *t > 0.0 && *t < 500.0) {
                app.doc.sheet.thickness = t;
            }
            app.dialogs.tune.now = st.tuning;
            app.update.memo = st.update;
            app.inbox = if st.inbox_off { None } else { Some(st.inbox.map(PathBuf::from).unwrap_or_else(default_inbox)) };
            app.saved_doc = app.doc.clone();
        }
        // Inbox watcher: a tiny thread looks at the folder once a second and only wakes the UI
        // when a file to import is there, so an idle window costs nothing.
        if let Ok(mut w) = app.inbox_watch.lock() {
            *w = app.inbox.clone();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let watch = app.inbox_watch.clone();
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let dir = watch.lock().ok().and_then(|w| w.clone());
                    let Some(dir) = dir else { continue };
                    let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                    let any = rd.flatten().any(|e| {
                        let p = e.path();
                        let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                        p.is_file()
                            && !name.starts_with('.')
                            && [".dxf", ".svg", ".sfg", ".nc", ".tap", ".png", ".jpg", ".jpeg"].iter().any(|x| name.ends_with(x))
                    });
                    if any {
                        ctx.request_repaint();
                    }
                }
            });
        }
        if let Some(p) = open {
            app.open_path_now(&p);
        }
        app
    }

    /// Block until the background font scan is done (needed before building text).
    pub fn ensure_fonts(&mut self) {
        if self.fonts.is_none()
            && let Some(rx) = self.font_rx.take()
        {
            if let Ok(f) = rx.try_recv() {
                self.fonts = Some(Arc::new(f));
                return;
            }
            if crate::files::WEB {
                self.font_rx = Some(rx);
                return;
            }
            match rx.recv_timeout(std::time::Duration::from_secs(20)) {
                Ok(f) => self.fonts = Some(Arc::new(f)),
                Err(_) => self.font_rx = Some(rx),
            }
        }
    }

    /// The machine to show and measure against. When the drawing's own isn't in the list this is
    /// another one, so it's only for looking: programs are written with `Setup::of`, which won't.
    pub fn machine(&self) -> Machine {
        self.lib.machine_of(&self.doc).ok().or(self.lib.machines.first()).cloned().unwrap_or_else(|| library::builtin_machines().remove(0))
    }

    /// The post-processor of the job's machine.
    pub fn post(&self) -> Option<&sheetforge_core::post::Post> {
        self.lib.machine_of(&self.doc).and_then(|m| self.lib.post_of(m)).ok()
    }

    /// "Save .nc", with the ending this table's programs have.
    pub fn save_label(&self) -> String {
        format!("Save .{}", self.post().map_or("nc", |p| &p.extension))
    }

    pub fn status(&mut self, s: String) {
        self.status_msg = (s, self.time);
    }

    /// How many steps Undo keeps (each is a whole drawing).
    const UNDO_LIMIT: usize = 200;

    /// Record `before` as an undo step (the one way onto the undo stack).
    pub fn push_undo(&mut self, before: Document) {
        self.push_step(UndoStep { doc: before, file: None });
    }

    fn push_step(&mut self, step: UndoStep) {
        self.undo_serial += 1;
        self.nodes.stale = true;
        self.undo.push(step);
        if self.undo.len() > Self::UNDO_LIMIT {
            let extra = self.undo.len() - Self::UNDO_LIMIT;
            self.undo.drain(..extra);
        }
        // Kept until the next step, so a change that fails can put Redo back (see `rollback`).
        self.redo_stash = std::mem::take(&mut self.redo);
        self.last_checkpoint = (String::new(), self.time);
    }

    pub fn checkpoint(&mut self) {
        self.push_undo(self.doc.clone());
    }

    /// An edit right after `checkpoint` didn't work: put the drawing back as it was, without
    /// adding a Redo step and without losing the Redo history the checkpoint cleared.
    pub fn rollback(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.doc = s.doc;
            if let Some((path, saved)) = s.file {
                self.path = path;
                self.saved_doc = *saved;
            }
            self.redo = std::mem::take(&mut self.redo_stash);
            self.after_doc_swap();
        }
    }

    /// Replace the whole document (New, Open, Recover, an agent opening a project). Undo brings
    /// the old drawing back together with its file name and saved state.
    pub fn replace_doc(&mut self, doc: Document, path: Option<PathBuf>, saved: bool) {
        let step = UndoStep { doc: self.doc.clone(), file: Some((self.path.clone(), Box::new(self.saved_doc.clone()))) };
        self.push_step(step);
        self.doc = doc;
        self.path = path;
        if saved {
            self.saved_doc = self.doc.clone();
        } else {
            // Recovered work isn't saved anywhere yet: compare against an empty drawing.
            self.saved_doc = Document::default();
        }
        self.sel.clear();
        self.gcode_preview = None;
        self.sketch_edit = None;
        self.dialogs.script_last_group = None;
        self.dialogs.machine_notice = None;
        self.ix.align_refs.clear();
        if self.tool == Tool::Points {
            self.tool = Tool::Select;
        }
        self.after_doc_swap();
    }

    /// Undo/Redo: swap `step` in, returning the step that brings the current state back.
    fn swap_step(&mut self, step: UndoStep) -> UndoStep {
        let back = UndoStep {
            doc: std::mem::replace(&mut self.doc, step.doc),
            file: step.file.as_ref().map(|_| (self.path.clone(), Box::new(self.saved_doc.clone()))),
        };
        if let Some((path, saved)) = step.file {
            self.path = path;
            self.saved_doc = *saved;
            self.sketch_edit = None;
            self.dialogs.script_last_group = None;
            self.gcode_preview = None;
        }
        back
    }

    /// Checkpoint unless the same `key` was checkpointed in the last second (slider drags).
    pub fn checkpoint_coalesce(&mut self, key: &str, before: Document) {
        if self.last_checkpoint.0 == key && self.time - self.last_checkpoint.1 < 1.0 {
            self.last_checkpoint.1 = self.time;
            self.nodes.stale = true;
            return;
        }
        self.push_undo(before);
        self.last_checkpoint = (key.to_string(), self.time);
    }

    /// The whole drawing was replaced (undo, redo, rollback): anything that points into the old
    /// one by position (picked points and curves, a chain being drawn) is no longer valid.
    fn after_doc_swap(&mut self) {
        self.sel.retain(|id| self.doc.entity(*id).is_some());
        if self.sketch_edit.is_some_and(|id| self.doc.entity(id).is_none()) {
            self.sketch_edit = None;
        }
        // Anything the script window made may be gone (or its id reused by something else).
        if self.dialogs.script_last_group.is_some_and(|g| !self.doc.groups.iter().any(|x| x.id == g)) {
            self.dialogs.script_last_group = None;
        }
        self.nodes.reset();
        self.node.sel.clear();
        self.node.drag = None;
        self.node.hover = None;
        self.node.edit_dim = None;
        self.node.report = None;
        self.node.state = None;
        self.node.grab = None;
        self.node.box_from = None;
        self.node.mirror = None;
        self.ix.chain_last = None;
        self.ix.pending_tangent = None;
        self.ix.drag_move = None;
        self.ix.handle = None;
        if self.ix.group_focus.is_some_and(|g| !self.doc.entities.iter().any(|e| e.group == Some(g))) {
            self.ix.group_focus = None;
        }
    }

    pub fn do_undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            let back = self.swap_step(s);
            self.redo.push(back);
            self.after_doc_swap();
            self.status(format!("Undo ({} more step{})", self.undo.len(), if self.undo.len() == 1 { "" } else { "s" }));
        }
    }
    pub fn do_redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let back = self.swap_step(s);
            self.undo.push(back);
            self.after_doc_swap();
            self.status("Redo".into());
        }
    }

    pub fn active_layer(&mut self) -> Id {
        self.doc.default_layer()
    }

    pub fn dirty(&self) -> bool {
        self.doc != self.saved_doc
    }

    pub fn title(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into());
        format!("{}{} — SheetForge", name, if self.dirty() { " •" } else { "" })
    }

    // ------------------------------------------------------------------ toolpath

    pub fn refresh_toolpath(&mut self) {
        if self.tp_source.as_ref().is_some_and(|s| s.matches(&self.doc)) {
            return;
        }
        let tp = cam::generate(&self.doc);
        self.toolpath = Some(tp);
        self.tp_source = Some(TpSource::of(&self.doc));
        self.tp_gen += 1;
        self.sim_plan = self.toolpath.as_ref().map(|tp| SimPlan::build(&self.doc, tp, &self.machine()));
        if let Some(p) = &self.sim_plan {
            self.sim.t = self.sim.t.min(p.total);
        }
    }

    /// The G-code for this drawing, one program per sheet that has something to cut.
    pub fn programs(&mut self, dry: bool) -> Result<Vec<job::Program>, String> {
        self.refresh_toolpath();
        let tp = self.toolpath.as_ref().ok_or("No toolpath")?;
        job::programs(&self.doc, tp, &self.lib, &self.file_stem("untitled"), dry)
    }

    /// The open project's name, without the folder and extension.
    pub fn file_stem(&self, or: &str) -> String {
        self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| or.into())
    }

    /// Open the G-code window, or say why there's no program.
    pub fn show_gcode(&mut self) -> Result<(), String> {
        self.programs(false)?;
        self.dialogs.gcode_open = true;
        self.dialogs.gcode_external = false;
        self.dialogs.gcode_key = None;
        Ok(())
    }

    /// Save the programs: `path`, or name-sheet1.nc, name-sheet2.nc… beside it.
    fn write_programs(&mut self, path: &Path, progs: &[job::Program], extension: &str) -> bool {
        let mut names = vec![];
        for p in progs {
            let to = job::program_path(path, p.sheet, self.doc.sheet_count, extension);
            let name = to.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if let Err(e) = crate::files::write(&to, &p.gcode) {
                let done = if names.is_empty() { String::new() } else { format!(" (already written: {})", names.join(", ")) };
                self.error(format!("Couldn't write {name}: {e}{done}"));
                return false;
            }
            names.push(name);
        }
        self.status(match progs {
            [one] if self.doc.sheet_count <= 1 => format!("{} ({} lines)", crate::files::shown(path), one.gcode.lines().count()),
            _ => format!("Wrote {} programs, one per sheet: {}", names.len(), names.join(", ")),
        });
        true
    }

    // ------------------------------------------------------------------ files

    /// Do `action` now, or first ask "Save changes?" when the drawing has unsaved work.
    pub fn guard(&mut self, action: Pending) {
        if self.dirty() && !self.doc.entities.is_empty() {
            self.pending = Some(action);
        } else {
            self.run_pending(action);
        }
    }

    fn run_pending(&mut self, action: Pending) {
        match action {
            Pending::New => self.new_doc(),
            Pending::Open(p) => {
                self.open_path_now(&p);
            }
            Pending::Quit | Pending::Restart(_) => {
                if let Pending::Restart(exe) = action {
                    crate::update::restart_after_closing(exe, self.path.as_deref());
                }
                self.allow_close = true;
                self.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// The "Save changes?" window.
    fn pending_window(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending.clone() else { return };
        let name = self.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "This drawing".into());
        let what = match &action {
            Pending::New => "starting a new drawing",
            Pending::Open(_) => "opening another project",
            Pending::Quit => "closing SheetForge",
            Pending::Restart(_) => "restarting SheetForge",
        };
        let mut choice: Option<u8> = None;
        egui::Modal::new(egui::Id::NULL.with("save_changes")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.label(RichText::new("Save changes?").size(17.0).strong());
            ui.add_space(4.0);
            ui.label(format!("{name} has changes that aren't saved. Save them before {what}?"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Save").strong()).clicked() {
                    choice = Some(0);
                }
                if ui.button("Don't save").clicked() {
                    choice = Some(1);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    choice = Some(2);
                }
            });
        });
        match choice {
            Some(0) => {
                self.pending = None;
                self.save(false);
                // Saved (the desktop dialog answers at once): carry on. Cancelled: stay.
                if !self.dirty() {
                    self.run_pending(action);
                }
            }
            Some(1) => {
                self.pending = None;
                // Undo still brings the drawing back after New/Open.
                self.saved_doc = self.doc.clone();
                self.run_pending(action);
            }
            Some(2) => self.pending = None,
            _ => {}
        }
    }

    pub fn new_doc(&mut self) {
        self.replace_doc(self.doc.fresh(), None, true);
        self.zoom_extents();
    }

    /// Ask for a file and act on it (now on the desktop; when the browser hands it over on
    /// the web).
    pub fn pick_file(&mut self, kind: crate::files::Pick, filters: crate::files::Filters) {
        if let Some(p) = crate::files::pick(kind, filters, &self.egui_ctx) {
            self.on_picked(kind, p);
        }
    }

    pub fn on_picked(&mut self, kind: crate::files::Pick, p: PathBuf) {
        use crate::files::Pick;
        match kind {
            Pick::Open => self.open_path(&p),
            Pick::Trace => self.dialogs.open_trace(&p),
            Pick::Underlay => {
                self.checkpoint();
                self.underlay_failed = None;
                self.doc.underlay = Some(sheetforge_core::doc::Underlay { path: p.display().to_string(), pos: v2(12.7, 12.7), width: 12.0 * 25.4, opacity: 0.5, visible: true });
                self.zoom_extents();
            }
        }
    }

    pub fn open_dialog(&mut self) {
        let filters: crate::files::Filters = &[
            ("All supported", &["sfg", "dxf", "svg", "png", "jpg", "jpeg", "bmp", "webp", "gif", "nc", "tap", "gcode", "ngc", "gm"]),
            ("SheetForge project", &["sfg"]),
            ("Drawings", &["dxf", "svg"]),
            ("Images (trace)", crate::files::IMAGES),
            ("G-code (preview)", &["nc", "tap", "gcode", "ngc", "gm"]),
        ];
        self.pick_file(crate::files::Pick::Open, filters);
    }

    /// Open a file the user picked: a project replaces the drawing, so unsaved work is asked
    /// about first. Drawings and images are added; G-code is previewed.
    pub fn open_path(&mut self, p: &Path) {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if matches!(ext.as_str(), "sfg" | "json") {
            self.guard(Pending::Open(p.to_path_buf()));
        } else {
            self.open_path_now(p);
        }
    }

    /// False (and it says why) when the file couldn't be opened.
    pub fn open_path_now(&mut self, p: &Path) -> bool {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "sfg" | "json" => match sheetforge_core::util::read_text(p).map_err(|e| e.to_string()).and_then(|s| Document::load_json(&s)) {
                Ok(d) => {
                    let mine = self.doc.machine.clone();
                    self.replace_doc(d, Some(p.to_path_buf()), true);
                    if self.doc.machine != mine {
                        self.dialogs.machine_notice = Some(mine);
                    }
                    self.zoom_extents();
                    self.status(format!("Opened {}", p.display()));
                    self.push_recent(p);
                    if let Err(e) = self.lib.machine_of(&self.doc).map(|_| ()) {
                        self.error(e);
                    }
                    return true;
                }
                Err(e) => self.error(format!("Could not open project: {e}")),
            },
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" => {
                self.dialogs.open_trace(p);
                return self.dialogs.trace.is_some();
            }
            "nc" | "tap" | "gcode" | "ngc" | "gm" | "txt" => match sheetforge_core::util::read_text(p) {
                Ok(s) => {
                    let g = import::parse_gcode(&s);
                    self.status(format!("G-code preview: {} moves, {} pierces from {}", g.paths.len(), g.pierces.len(), p.display()));
                    self.gcode_preview = Some(g);
                    self.dialogs.gcode_text = s;
                    self.dialogs.gcode_open = true;
                    self.dialogs.gcode_external = true;
                    return true;
                }
                Err(e) => self.error(e.to_string()),
            },
            _ => return self.import_path(p),
        }
        false
    }

    pub fn import_dialog(&mut self) {
        self.pick_file(crate::files::Pick::Open, &[("Drawings & images", &["dxf", "svg", "png", "jpg", "jpeg", "bmp", "webp", "gif"])]);
    }

    pub fn import_path(&mut self, p: &Path) -> bool {
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
            // Text left in an SVG needs the fonts.
            self.ensure_fonts();
        }
        match import::import_file(p, self.doc.units, self.fonts.as_deref()) {
            Ok(imp) => {
                let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                let n = self.add_imported(imp, &name, true);
                let bb = self.doc.bbox_of(&self.sel);
                let u = self.doc.units;
                self.status(format!("Imported {n} shapes from {} · {} × {} {}", p.display(), u.fmt(bb.w()), u.fmt(bb.h()), u.suffix()));
                self.push_recent(p);
                n > 0
            }
            Err(e) => {
                self.error(e);
                false
            }
        }
    }

    /// Add imported contours as one group; returns the number of entities added.
    pub fn add_imported(&mut self, imp: Imported, name: &str, place: bool) -> usize {
        // Traced pictures were sized in the trace window; drawings get the size check.
        let traced = imp.image_mm.is_some();
        if imp.count() == 0 {
            self.error("Nothing to import (no geometry found)".into());
            return 0;
        }
        for w in &imp.warnings {
            self.dialogs.log.push(format!("{name}: {w}"));
        }
        self.checkpoint();
        let guessed = imp.units_guessed;
        self.sel = edit::add_imported(&mut self.doc, imp, name, place);
        let n = self.sel.len();
        let bb = self.doc.bbox_of(&self.sel);
        if bb.w() > self.doc.sheet.w || bb.h() > self.doc.sheet.h {
            self.dialogs.log.push(format!("{name}: {:.2} × {:.2} {} is bigger than the sheet", self.doc.units.from_mm(bb.w()), self.doc.units.from_mm(bb.h()), self.doc.units.suffix()));
        }
        // A size that looks like the wrong units (no units in the file, bigger than the sheet,
        // or smaller than a washer): ask, with a one-click fix.
        let tiny = bb.w().max(bb.h()) < 0.25 * 25.4;
        let huge = bb.w() > self.doc.sheet.w || bb.h() > self.doc.sheet.h;
        if !bb.is_empty() && (guessed || tiny || huge) && !traced {
            self.dialogs.import_check = Some((self.sel.clone(), name.to_string(), guessed));
        }
        self.zoom_extents();
        n
    }

    /// Scale the shapes just imported by `k` (a units fix) and put them back on the sheet.
    pub fn rescale_import(&mut self, ids: &[Id], k: f64) {
        let bb = self.doc.bbox_of(ids);
        if bb.is_empty() {
            return;
        }
        self.checkpoint();
        let xf = Xform::translate(-bb.min).then(&Xform::scale(k, k)).then(&Xform::translate(bb.min));
        self.doc.transform_entities(ids, &xf, self.fonts.as_deref());
        let nb = self.doc.bbox_of(ids);
        // A free spot among the other shapes (not beside where these were a moment ago).
        let mut others = self.doc.clone();
        others.remove_entities(ids);
        let at = edit::placement_for(&others, nb.size());
        self.doc.transform_entities(ids, &Xform::translate(at - nb.min), self.fonts.as_deref());
        self.sel = ids.to_vec();
        let nb = self.doc.bbox_of(ids);
        let u = self.doc.units;
        self.status(format!("Rescaled: now {} × {} {}", u.fmt(nb.w()), u.fmt(nb.h()), u.suffix()));
        self.zoom_extents();
    }

    pub fn save(&mut self, save_as: bool) {
        let path = if save_as || self.path.is_none() {
            let name = self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "design.sfg".into());
            match crate::files::save_path(None, &[("SheetForge project", &["sfg"])], &name) {
                // "sign v1.2" stays "sign v1.2.sfg" (with_extension would cut it to "sign v1.sfg").
                Some(p) if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sfg")) => p,
                Some(p) => {
                    let mut s = p.into_os_string();
                    s.push(".sfg");
                    PathBuf::from(s)
                }
                None => return,
            }
        } else {
            self.path.clone().unwrap()
        };
        match crate::files::write(&path, self.doc.save_json()) {
            Ok(_) => {
                self.saved_doc = self.doc.clone();
                self.status(crate::files::shown(&path));
                self.push_recent(&path);
                self.path = Some(path);
            }
            Err(e) => self.error(format!("Save failed: {e}")),
        }
    }

    pub fn export(&mut self, kind: &str) {
        let (filter, ext) = match kind {
            "dxf" => ("DXF", "dxf"),
            _ => ("SVG", "svg"),
        };
        let Some(path) = crate::files::save_path(None, &[(filter, &[ext])], &format!("export.{ext}")) else { return };
        let res = match kind {
            "dxf" => sheetforge_core::export::export_dxf(&self.doc, self.doc.units).and_then(|b| crate::files::write(&path, b)),
            _ => crate::files::write(&path, sheetforge_core::export::export_svg(&self.doc)),
        };
        match res {
            Ok(_) => self.status(crate::files::shown(&path)),
            Err(e) => self.error(e),
        }
    }

    fn welcome_card(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        // Fits a phone screen: narrower card, buttons wrap onto two rows.
        // On a short screen the card scrolls instead of running under the toolbars.
        let size = egui::vec2(460.0f32.min(rect.width() - 16.0).max(200.0), 330.0f32.min(rect.height() - 16.0).max(120.0));
        let r = egui::Rect::from_center_size(rect.center(), size);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.set_clip_rect(rect);
        egui::Frame::new().fill(theme::PANEL.gamma_multiply(0.97)).stroke(egui::Stroke::new(1.0, theme::BORDER)).corner_radius(12).inner_margin(18).show(&mut child, |ui| {
            ui.set_width(size.x - 36.0);
            egui::ScrollArea::vertical().id_salt("welcome").max_height(size.y - 36.0).show(ui, |ui| {
            ui.label(RichText::new("SheetForge").size(22.0).strong().color(theme::ACCENT));
            ui.label(RichText::new("Plasma CAD/CAM — draw, nest, cut.").color(theme::TEXT_DIM));
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                if icons::big_button(ui, Icon::Import, "Import art", false, "DXF or SVG (or drag a file onto the window)").clicked() {
                    self.import_dialog();
                }
                if icons::big_button(ui, Icon::Image, "Trace image", false, "Turn a PNG/JPG into cut paths").clicked() {
                    self.pick_file(crate::files::Pick::Trace, &[("Images", crate::files::IMAGES)]);
                }
                if icons::big_button(ui, Icon::Gear, "Make a part", false, "Flanges, gears, signs, mandalas…").clicked() {
                    self.dialogs.generator_open = true;
                    self.set_ribbon(Ribbon::Draw);
                }
                if icons::big_button(ui, Icon::Text, "Sign / name", false, "Make a name sign: text, border, bridges and mounting holes").clicked() {
                    self.ensure_fonts();
                    self.makers.sign_open = true;
                    self.set_ribbon(Ribbon::Draw);
                }
                if icons::big_button(ui, Icon::Open, "Open project", false, "Open a .sfg project").clicked() {
                    self.open_dialog();
                }
            });
            ui.add_space(8.0);
            if !self.recent.is_empty() && !crate::files::WEB {
                ui.label(RichText::new("RECENT").small().strong().color(theme::TEXT_DIM));
                for r in self.recent.clone().into_iter().take(5) {
                    let name = Path::new(&r).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(r.clone());
                    if ui.link(name).on_hover_text(&r).clicked() {
                        self.open_path(Path::new(&r));
                    }
                }
            } else {
                ui.add(egui::Label::new(RichText::new(if crate::files::WEB {
                    "Tip: drop DXF, SVG, PNG or .nc files on the page, or tap Import. Everything stays on this device."
                } else {
                    "Tip: drop DXF, SVG, PNG or .nc files anywhere on the window."
                }).color(theme::TEXT_DIM)).wrap());
            }
            ui.add_space(6.0);
            let m = self.machine();
            ui.add(egui::Label::new(RichText::new(format!("Machine: {} · post: {}", m.name, m.post)).small().color(theme::TEXT_DIM)).wrap());
            });
        });
    }

    pub fn save_selection_as_part(&mut self, name: &str) {
        let ents = self.doc.picked(&self.sel);
        if ents.is_empty() || name.trim().is_empty() {
            return;
        }
        let part = library::LibraryPart::from_entities(name.trim(), &ents);
        match self.lib.save_part(&part) {
            Ok(_) => self.status(format!("Saved \"{}\" to your parts library", part.name)),
            Err(e) => self.error(format!("Couldn't save the part: {e}")),
        }
    }

    pub fn insert_part(&mut self, i: usize) {
        let Some(part) = self.lib.parts.get(i).cloned() else { return };
        // Drop it at the view centre.
        let xf = Xform::translate(self.view.center - part.size() * 0.5);
        self.checkpoint();
        let layer = self.active_layer();
        self.sel = edit::add_grouped(&mut self.doc, layer, &part.name, part.contours.iter().map(|c| c.transformed(&xf)));
        self.status(format!("Inserted {}", part.name));
    }

    pub fn export_job_sheet(&mut self) {
        let stem = self.file_stem("job");
        let Some(path) = crate::files::save_path(None, &[("HTML", &["html"])], &format!("{stem}-job-sheet.html")) else { return };
        let html = sheetforge_core::api::job_sheet_html(&self.doc, &self.lib, &stem);
        match crate::files::write(&path, html) {
            Ok(_) => self.status(format!("Job sheet: {}", crate::files::shown(&path))),
            Err(e) => self.error(e.to_string()),
        }
    }

    /// Save G-code (or a dry run) after the job check: problems open "Before you save".
    pub fn request_gcode_save(&mut self, dry: bool) {
        let findings = crate::dialogs::design_check(self);
        if findings.iter().any(|f| f.level >= sheetforge_core::check::Level::Warn) {
            self.dialogs.preflight = Some((dry, findings));
        } else {
            self.save_gcode_now(dry);
        }
    }

    pub fn save_gcode_now(&mut self, dry: bool) {
        if dry {
            self.save_dry_run_now();
        } else {
            self.save_gcode_file_now();
        }
    }

    pub fn save_dry_run_dialog(&mut self) {
        self.request_gcode_save(true);
    }

    fn save_dry_run_now(&mut self) {
        let ext = Setup::of(&self.doc, &self.lib).map(|s| s.post.extension.clone());
        match ext.and_then(|e| Ok((e, self.programs(true)?))) {
            Ok((ext, progs)) => {
                let stem = self.gcode_stem();
                if let Some(path) = crate::files::save_path(None, &[("G-code", &[ext.as_str(), "nc", "tap"])], &format!("{stem}-DRYRUN.{ext}")) {
                    self.write_programs(&path, &progs, &ext);
                }
            }
            Err(e) => self.error(e),
        }
    }

    pub fn save_gcode_dialog(&mut self) {
        self.request_gcode_save(false);
    }

    /// A default name for the G-code: the project (or first part) plus the sheet, like
    /// "bracket-14ga", so the right file goes on the right sheet.
    pub fn gcode_stem(&self) -> String {
        let base = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .or_else(|| self.doc.groups.first().map(|g| g.name.clone()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "job".into());
        let base: String = base.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else if c == ' ' { '-' } else { '_' }).collect();
        let thick = sheetforge_core::library::thickness_name(&self.doc.sheet.material, self.doc.sheet.thickness)
            .map(|t| t.replace(" ga", "ga").replace('/', "-").replace('"', "in"))
            .unwrap_or_else(|| format!("{}{}", self.doc.units.fmt(self.doc.sheet.thickness).trim_end_matches('0').trim_end_matches('.'), self.doc.units.suffix()));
        format!("{base}-{thick}")
    }

    fn save_gcode_file_now(&mut self) {
        let setup = Setup::of(&self.doc, &self.lib).map(|s| (s.post.name.clone(), s.post.extension.clone()));
        match setup.and_then(|s| Ok((s, self.programs(false)?))) {
            Ok(((post_name, ext), progs)) => {
                let stem = self.gcode_stem();
                let title = if progs.len() > 1 { format!("Save G-code for {post_name} ({} sheets, one file each)", progs.len()) } else { format!("Save G-code for {post_name}") };
                if let Some(path) = gcode_path(&title, &stem, &ext)
                    && self.write_programs(&path, &progs, &ext)
                    && let Some(op) = self.doc.main_cut_op()
                {
                    let msg = format!("{} · set the cutter to {:.0} A and test on scrap first", self.status_msg.0, op.tool.amps);
                    self.status(msg);
                }
            }
            Err(e) => self.error(e),
        }
    }

    /// Keep the leftover of sheet `k` in the remnant library.
    pub fn save_leftover(&mut self, k: usize, strip: bool) {
        let clearance = self.doc.main_kerf() + self.dialogs.nest_opts.spacing.max(0.125 * 25.4);
        match sheetforge_core::nest::leftover(&self.doc, k, clearance, strip) {
            Some((c, area)) => {
                let u = self.doc.units;
                let bb = c.bbox();
                let name = format!(
                    "{} {} {} × {}{}",
                    self.doc.sheet.material,
                    u.fmt(self.doc.sheet.thickness),
                    u.fmt(bb.w()),
                    u.fmt(bb.h()),
                    if strip { "" } else { " (shaped)" }
                );
                let r = library::remnant_from(&self.doc.sheet, &c, strip, &name);
                if let Err(e) = self.lib.add_remnant(r) {
                    self.error(format!("Couldn't save the remnant: {e}"));
                    return;
                }
                self.status(format!("Saved remnant \"{name}\" ({:.0}% of the sheet) — find it in Parts ▸ Remnants", area / (self.doc.sheet.w * self.doc.sheet.h) * 100.0));
            }
            None => self.status("Nothing worth keeping on that sheet (less than 2\" wide or 3% of the sheet)".into()),
        }
    }

    pub fn error(&mut self, e: String) {
        // The shared functions say what's wrong mid-sentence; here it stands on its own.
        let e = e.chars().take(1).flat_map(char::to_uppercase).chain(e.chars().skip(1)).collect::<String>();
        self.dialogs.log.push(format!("Error: {e}"));
        self.status(format!("⚠ {e}"));
    }

    // ------------------------------------------------------------------ edit actions

    /// Change the selected shapes as one Undo step. If it can't be done, say why and leave the
    /// drawing (and Redo) alone.
    pub fn edit<T>(&mut self, f: impl FnOnce(&mut Document, &[Id]) -> Result<T, String>) -> Option<T> {
        // Cheap: shapes are shared with the copy until one of them changes.
        let mut d = self.doc.clone();
        match f(&mut d, &self.sel) {
            Ok(v) => {
                if d != self.doc {
                    let before = std::mem::replace(&mut self.doc, d);
                    self.push_undo(before);
                }
                Some(v)
            }
            Err(e) => {
                self.error(e);
                None
            }
        }
    }

    pub fn delete_selection(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        self.checkpoint();
        let n = self.sel.len();
        self.doc.remove_entities(&self.sel);
        self.sel.clear();
        self.status(format!("Deleted {n} object(s)"));
    }

    pub fn transform_selection(&mut self, xf: Xform, what: &str) {
        if self.sel.is_empty() {
            return;
        }
        self.checkpoint();
        let ids = self.sel.clone();
        self.doc.transform_entities(&ids, &xf, self.fonts.as_deref());
        self.status(format!("{what} {} object(s)", ids.len()));
    }

    pub fn sel_center(&self) -> V2 {
        self.doc.bbox_of(&self.sel).center()
    }

    pub fn rotate_selection(&mut self, deg: f64) {
        let c = self.sel_center();
        self.transform_selection(Xform::about(c, Xform::rotate(deg.to_radians())), "Rotated");
    }

    pub fn mirror_selection(&mut self, horizontal: bool) {
        let c = self.sel_center();
        let s = if horizontal { Xform::scale(-1.0, 1.0) } else { Xform::scale(1.0, -1.0) };
        self.transform_selection(Xform::about(c, s), "Mirrored");
    }

    pub fn duplicate_selection(&mut self) {
        if self.sel.is_empty() {
            return;
        }
        self.checkpoint();
        let bb = self.doc.bbox_of(&self.sel);
        let off = v2(bb.w() + 0.25 * 25.4, 0.0);
        let ids = self.sel.clone();
        self.sel = self.doc.duplicate(&ids, off);
    }

    pub fn copy(&mut self) {
        self.clipboard = edit::Clip::copy(&self.doc, &self.sel);
        self.status(format!("Copied {}", self.clipboard.entities.len()));
    }

    /// Paste at the cursor.
    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        self.checkpoint();
        let by = self.ix.cursor - self.clipboard.bbox().center();
        self.sel = self.clipboard.paste(&mut self.doc, by, self.fonts.as_deref());
    }

    pub fn select_all(&mut self) {
        self.sel = self.doc.entities.iter().filter(|e| self.doc.layer(e.layer).is_some_and(|l| l.visible && !l.locked)).map(|e| e.id).collect();
    }

    pub fn group_selection(&mut self) {
        if self.sel.len() < 2 {
            return;
        }
        self.checkpoint();
        let g = self.doc.add_group("Group");
        for id in self.sel.clone() {
            if let Some(e) = self.doc.entity_mut(id) {
                e.group = Some(g);
            }
        }
        self.status("Grouped".into());
    }

    pub fn ungroup_selection(&mut self) {
        self.checkpoint();
        for id in self.sel.clone() {
            if let Some(e) = self.doc.entity_mut(id) {
                e.group = None;
            }
        }
        self.status("Ungrouped".into());
    }

    /// Split shapes with several outlines into one shape per outline.
    pub fn explode_selection(&mut self) {
        if let Some(ids) = self.edit(|d, ids| Ok(edit::explode(d, ids))) {
            self.sel = ids;
        }
    }

    /// Join open paths whose ends touch.
    pub fn join_selection(&mut self, tol: f64) {
        if let Some(j) = self.edit(|d, ids| edit::join(d, ids, tol)) {
            self.status(format!("Joined {} open paths → {} ({} closed)", j.open_before, j.ids.len(), j.closed));
            self.sel = j.ids;
        }
    }

    pub fn boolean_selection(&mut self, op: sheetforge_core::geom::BoolOp) {
        if let Some(id) = self.edit(|d, ids| edit::boolean(d, ids, op)) {
            self.sel = vec![id];
            self.status(format!("{op:?} done"));
        }
    }

    pub fn weld_selection(&mut self) {
        if let Some((id, n)) = self.edit(edit::weld) {
            self.sel = vec![id];
            self.status(format!("Welded into {n} outlines"));
        }
    }

    pub fn offset_selection(&mut self, dist: f64, keep_original: bool) {
        if let Some(ids) = self.edit(|d, ids| edit::offset(d, ids, dist, keep_original)) {
            self.sel = ids;
        }
    }

    pub fn fillet_selection(&mut self, r: f64, chamfer: bool) {
        if let Some((n, smaller)) = self.edit(|d, ids| edit::corners(d, ids, r, chamfer)) {
            let note = if smaller > 0 { format!(" ({smaller} made smaller to fit short edges)") } else { String::new() };
            self.status(format!("{} {n} corners{note}", if chamfer { "Chamfered" } else { "Rounded" }));
        }
    }

    pub fn simplify_selection(&mut self, tol: f64) {
        if let Some((before, after)) = self.edit(|d, ids| Ok(edit::simplify(d, ids, tol))) {
            self.status(format!("Simplified {before} → {after} vertices"));
        }
    }

    /// Import new files that appear in the inbox folder, then move them to Inbox/imported.
    pub fn poll_inbox(&mut self) {
        let Some(dir) = self.inbox.clone() else { return };
        if self.time - self.last_inbox_poll < 1.0 {
            return;
        }
        self.last_inbox_poll = self.time;
        let _ = std::fs::create_dir_all(&dir);
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        let mut ready = vec![];
        let mut sizes = std::collections::HashMap::new();
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !p.is_file() || self.inbox_stuck.contains(&p) || name.starts_with('.') || name.ends_with(".tmp") || name.ends_with(".part") {
                continue;
            }
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !matches!(ext.as_str(), "dxf" | "svg" | "sfg" | "nc" | "tap" | "gm" | "png" | "jpg" | "jpeg") {
                continue;
            }
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            // Import once the size has been stable for a poll (the writer has finished).
            if size > 0 && self.inbox_seen.get(&p) == Some(&size) {
                ready.push(p.clone());
            }
            sizes.insert(p, size);
        }
        self.inbox_seen = sizes;
        for from in ready {
            self.inbox_seen.remove(&from);
            let name = from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let part = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let (stem, ext) = (part(from.file_stem()), part(from.extension()));
            // Out of the inbox first, then opened from where it'll stay (Recent files and a
            // picture used as a reference go on pointing to it).
            let to = |folder: &str| {
                let _ = std::fs::create_dir_all(dir.join(folder));
                sheetforge_core::util::free_name(&dir.join(folder), &stem, &ext)
            };
            let p = to("imported");
            if let Err(e) = std::fs::rename(&from, &p) {
                self.error(format!("Inbox: can't move {name}, so it wasn't imported: {e}"));
                self.inbox_stuck.insert(from);
                continue;
            }
            let before = self.doc.entities.len();
            let is_project = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sfg") || e.eq_ignore_ascii_case("json"));
            let ok = if is_project {
                // A project in the inbox adds its shapes; it never replaces the drawing you're
                // working on (or becomes the file Save writes to).
                match sheetforge_core::util::read_text(&p).map_err(|e| e.to_string()).and_then(|t| Document::load_json(&t)) {
                    Ok(d) => {
                        let mut imp = import::Imported::default();
                        for e in &d.entities {
                            let layer = d.layer(e.layer).map(|l| l.name.clone()).unwrap_or_else(|| "Inbox".into());
                            match imp.layers.iter_mut().find(|(n, _)| *n == layer) {
                                Some((_, v)) => v.extend(e.contours.iter().cloned()),
                                None => imp.layers.push((layer, e.contours.clone())),
                            }
                        }
                        self.add_imported(imp, &name, true) > 0
                    }
                    Err(e) => {
                        self.error(format!("Inbox: {name}: {e}"));
                        false
                    }
                }
            } else {
                self.open_path_now(&p)
            };
            if ok {
                let added = self.doc.entities.len().saturating_sub(before);
                self.status(format!("Inbox: imported {name} ({added} shapes)"));
                self.dialogs.log.push(format!("Inbox: imported {name}"));
            } else {
                // (What was wrong with it is in the status line already.)
                let kept = to("failed");
                let _ = std::fs::rename(&p, &kept);
                self.dialogs.log.push(format!("Inbox: {name} couldn't be imported; it's kept as {}", kept.display()));
            }
        }
    }

    pub fn push_recent(&mut self, p: &Path) {
        let s = p.display().to_string();
        self.recent.retain(|x| *x != s);
        self.recent.insert(0, s);
        self.recent.truncate(10);
    }

    pub fn align_selection(&mut self, how: &str) {
        let target = BBox::from_pts(V2::ZERO, v2(self.doc.sheet.w, self.doc.sheet.h));
        let bb = self.doc.bbox_of(&self.sel);
        if bb.is_empty() {
            return;
        }
        let m = 0.25 * 25.4;
        let d = match how {
            "origin" => v2(m, m) - bb.min,
            "center" => target.center() - bb.center(),
            "left" => v2(target.min.x + m - bb.min.x, 0.0),
            "right" => v2(target.max.x - m - bb.max.x, 0.0),
            "bottom" => v2(0.0, target.min.y + m - bb.min.y),
            "top" => v2(0.0, target.max.y - m - bb.max.y),
            _ => V2::ZERO,
        };
        self.transform_selection(Xform::translate(d), "Aligned");
    }

    // ------------------------------------------------------------------ frame

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let cmd = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        let cmd_shift = |k| KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, k);
        self.ctx_shift = ctx.input(|i| i.modifiers.shift);
        // While typing (script, post, sign text, a name…) Undo/Redo belong to the text box.
        let typing = ctx.egui_wants_keyboard_input();
        if !typing && (ctx.input_mut(|i| i.consume_shortcut(&cmd_shift(Key::Z))) || ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::Y)))) {
            self.do_redo();
        }
        if !typing && ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::Z))) {
            self.do_undo();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd_shift(Key::S))) {
            self.save(true);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::S))) {
            self.save(false);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::O))) {
            self.open_dialog();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::I))) {
            self.import_dialog();
        }
        if !typing && ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::N))) {
            self.guard(Pending::New);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::G)))
            && let Err(e) = self.show_gcode()
        {
            self.error(e);
        }
        // Alt+1…5 switch ribbon tabs (works in every tab, Simulate included).
        for (k, r) in [(Key::Num1, Ribbon::Draw), (Key::Num2, Ribbon::Sketch), (Key::Num3, Ribbon::Modify), (Key::Num4, Ribbon::Cam), (Key::Num5, Ribbon::Simulate)] {
            if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::ALT, k))) {
                self.set_ribbon(r);
            }
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if self.ribbon == Ribbon::Simulate {
            // The Simulate tab has its own keys (Space, Home) in the 3D view; editing keys like
            // Delete must not touch shapes you can't see.
            return;
        }
        if self.inline_keys(ctx) {
            return;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::A))) {
            if self.sketch_edit.is_some() {
                self.select_all_curves();
            } else if self.node_mode() && !self.sel.is_empty() {
                self.node_op(crate::node_edit::NodeOp::SelectAll);
            } else {
                self.select_all();
            }
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::D))) {
            self.duplicate_selection();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::C))) {
            self.copy();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::V))) {
            self.paste();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::X))) {
            self.copy();
            self.delete_selection();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&cmd(Key::R))) {
            self.rotate_selection(90.0);
        }
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k) && i.modifiers.is_none());
        if (pressed(Key::Delete) || pressed(Key::Backspace)) && !self.node_mode() && !self.sketch_select_mode() {
            self.delete_selection();
        }
        if pressed(Key::Escape) && !self.node_mode() && !self.sketch_select_mode() {
            // One Esc does one thing: here it's eaten so the sketch doesn't also close this frame.
            ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            self.ix.align_refs.clear();
            if !self.ix.pts.is_empty() || self.ix.measure.is_some() {
                self.ix.pts.clear();
                self.ix.measure = None;
                self.end_chain();
            } else if self.tool != Tool::Select {
                self.set_tool(Tool::Select);
            } else if let Some(g) = self.ix.group_focus.take() {
                // Leave the group: select it whole again.
                self.sel = self.doc.entities.iter().filter(|e| e.group == Some(g)).map(|e| e.id).collect();
                self.status("Back to the whole group".into());
            } else {
                self.sel.clear();
            }
        }
        // Sketch keys (SolidCraft-style): D dimension, O offset, and with a selection X / H / V.
        if self.sketch_edit.is_some() {
            if pressed(Key::D) {
                self.dimension_mode();
                return;
            }
            if pressed(Key::O) {
                self.set_mode(crate::sketch_ui::SkMode::Offset);
                return;
            }
            if pressed(Key::X) {
                self.toggle_construction();
                return;
            }
            if pressed(Key::A) && self.tool == Tool::Line && self.ix.pts.len() == 1 && self.ix.chain_last.is_some() {
                self.toggle_tangent_arc();
                return;
            }
            if pressed(Key::T) && self.node.sel.is_empty() {
                // T = trim in a sketch (SolidCraft); with a selection it's Tangent below.
                self.set_tool(Tool::Trim);
                return;
            }
            for (k, f) in [(Key::M, crate::sketch_screen::FormKind::Move), (Key::G, crate::sketch_screen::FormKind::Move)] {
                if pressed(k) {
                    self.open_form(f);
                    return;
                }
            }
            if pressed(Key::P) {
                self.set_mode(crate::sketch_ui::SkMode::Project);
                return;
            }
            if pressed(Key::I) {
                self.set_tool(Tool::Measure);
                return;
            }
            // A key always starts the first way in its menu, the one it's shown beside, whatever
            // was picked there last (as in SolidCraft).
            for (k, t) in [(Key::L, Tool::Line), (Key::R, Tool::Rect), (Key::C, Tool::Circle), (Key::A, Tool::Arc), (Key::K, Tool::Slot)] {
                if pressed(k) {
                    self.draw_way(t, 0);
                    return;
                }
            }
            if !self.node.sel.is_empty() {
                for (k, what) in [(Key::H, "horizontal"), (Key::V, "vertical"), (Key::E, "equal"), (Key::T, "tangent")] {
                    if pressed(k) {
                        self.apply_constraint(what);
                        return;
                    }
                }
            }
        }
        if self.node_mode() && self.node_keys(ctx) {
            return;
        }
        let tools = [
            (Key::V, Tool::Select),
            (Key::H, Tool::Pan),
            (Key::L, Tool::Line),
            (Key::P, Tool::Polyline),
            (Key::R, Tool::Rect),
            (Key::C, Tool::Circle),
            (Key::A, Tool::Arc),
            (Key::G, Tool::Polygon),
            (Key::S, Tool::Star),
            (Key::K, Tool::Slot),
            (Key::E, Tool::Ellipse),
            (Key::T, Tool::Text),
            (Key::M, Tool::Measure),
            (Key::N, Tool::Points),
            (Key::X, Tool::Trim),
        ];
        for (k, t) in tools {
            if pressed(k) {
                self.set_tool(t);
            }
        }
        if pressed(Key::F) {
            self.zoom_extents();
        }
        let zoom_key = ctx.input(|i| i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) as i32 - ctx.input(|i| i.key_pressed(Key::Minus)) as i32;
        if zoom_key != 0 {
            let c = self.view.rect.center();
            self.view.zoom_at(c, if zoom_key > 0 { 1.25 } else { 0.8 });
        }
        if pressed(Key::Space) && self.sim.active {
            self.sim.playing = !self.sim.playing;
        }
        // Arrow nudge.
        let step = if ctx.input(|i| i.modifiers.shift) { self.grid_size * 10.0 } else { self.grid_size.max(0.1) };
        let mut d = V2::ZERO;
        if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
            d.x -= step;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
            d.x += step;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            d.y += step;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            d.y -= step;
        }
        if d != V2::ZERO && self.node_mode() && !self.nodes.sel.is_empty() {
            self.nudge_nodes(d);
        } else if d != V2::ZERO && !self.sel.is_empty() && self.sketch_edit.is_none() {
            let before = self.doc.clone();
            let ids = self.sel.clone();
            self.doc.transform_entities(&ids, &Xform::translate(d), self.fonts.as_deref());
            self.checkpoint_coalesce("nudge", before);
        }
    }

    pub fn set_tool(&mut self, t: Tool) {
        if t == Tool::Points && self.sketch_edit.is_none() {
            self.ribbon = Ribbon::Modify;
        } else if self.ribbon == Ribbon::Modify && !matches!(t, Tool::Select | Tool::Pan | Tool::Points | Tool::Trim | Tool::Measure | Tool::StartPoint) {
            // Drawing something new: the Draw tab has those tools.
            self.ribbon = Ribbon::Draw;
        } else if self.ribbon == Ribbon::Sketch && self.sketch_edit.is_none() && (t.sketches() || t == Tool::Text) {
            self.start_sketch();
        }
        if self.sketch_edit.is_none() || t != Tool::Select {
            self.node.sel.clear();
        }
        self.node.mode = None;
        self.node.mirror = None;
        self.node.form = None;
        self.node.new_dim = None;
        self.node.clicks.clear();
        self.node.box_from = None;
        if t != Tool::Points {
            self.nodes.sel.clear();
        }
        self.tool = t;
        self.ix.pts.clear();
        self.ix.measure = None;
        self.ix.inline = Default::default();
        self.ix.inline_focus = 0;
        self.end_chain();
        self.tool_opts.exact_a = 0.0;
        self.tool_opts.exact_b = 0.0;
        if t != Tool::Select && t != Tool::Pan {
            self.sim.active = false;
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
            for f in files {
                self.open_path(&f);
            }
        }
        // In a browser, dropped files are read in the background and arrive as picked files.
        #[cfg(target_arch = "wasm32")]
        {
            let handles = ctx.input(|i| i.raw.dropped_files.clone());
            if !handles.is_empty() {
                crate::files::read_dropped(handles, ctx);
            }
        }
        for (kind, p) in crate::files::take_picked() {
            self.on_picked(kind, p);
        }
    }

    /// Switch ribbon tab. Sketch picks up a selected sketch, Modify opens the selected shapes'
    /// nodes, Simulate frames the table.
    pub fn set_ribbon(&mut self, r: Ribbon) {
        if r == self.ribbon {
            return;
        }
        // Leaving the Sketch tab finishes the sketch; leaving Modify puts the nodes away.
        if self.sketch_edit.is_some() && r != Ribbon::Sketch {
            self.exit_sketch();
        }
        if self.tool == Tool::Points && r != Ribbon::Modify {
            self.set_tool(Tool::Select);
        }
        if r == Ribbon::Modify {
            self.set_tool(Tool::Points);
        }
        if r == Ribbon::Sketch {
            self.sketch_from = self.ribbon;
            // A sketch is already picked: carry on with it.
            if let [id] = self.sel[..]
                && self.sketch_of(id).is_some()
            {
                self.enter_sketch(id);
            }
        }
        if r == Ribbon::Simulate {
            self.set_tool(Tool::Select);
            self.sim.active = false;
            self.twin.track = None;
            self.twin.source.clear();
            self.twin.built_from = None;
            self.twin.t = 0.0;
            let v = self.twin.view;
            self.twin_set_view(v);
        }
        self.ribbon = r;
    }

    /// The Draw / Sketch / Modify / Cut / Simulate buttons.
    fn ribbon_tabs(&mut self, ui: &mut egui::Ui) {
        let tabs = [
            (Ribbon::Draw, "Draw", "1", "Draw and bring art in: open, import, save, lines, shapes, text, Trace (pictures to cut paths), and Make a part (signs, flanges, gears, brackets…)."),
            (Ribbon::Sketch, "Sketch", "2", "Precise sketching with dimensions and constraints: draw it roughly, then type the sizes. Lines, arcs, circles, slots, fillets, trim, offset, mirror."),
            (Ribbon::Modify, "Modify", "3", "Fix and change shapes you already have: edit nodes, find problems (little loops, specks, gaps), rotate, mirror, array, offset, corners, combine, bridges."),
            (Ribbon::Cam, "Cut (CAM)", "4", "How it gets cut: toolpath and metal preview, hole preview, start points, nesting, the design check, machine, posts, cut chart and kerf wizard. Then Save .nc for the table."),
            (Ribbon::Simulate, "Simulate", "5", "Watch a 3D model of your table run the real G-code: probing, pierces, cut heights, THC, with a timeline and run time."),
        ];
        for (r, name, key, tip) in tabs {
            let sel = self.ribbon == r;
            let g = ui.painter().layout_no_wrap(name.to_string(), egui::FontId::proportional(13.0), theme::TEXT);
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(g.size().x + 24.0, 25.0), egui::Sense::click());
            if sel {
                ui.painter().rect_filled(rect.shrink2(egui::vec2(1.0, 1.0)), 4.0, tab_color(r));
            } else if resp.hovered() {
                ui.painter().rect_filled(rect.shrink2(egui::vec2(1.0, 1.0)), 4.0, theme::HOVER_BG);
            }
            ui.painter().galley(rect.center() - g.size() / 2.0, g, theme::TEXT);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, sel, name));
            if resp.on_hover_text(format!("{tip}\n\nShortcut: Alt+{key}")).clicked() {
                self.set_ribbon(r);
            }
        }
    }

    fn panel_toggles(&mut self, ui: &mut egui::Ui, left: bool) {
        if left {
            if self.ribbon != Ribbon::Simulate {
                ui.toggle_value(&mut self.show_left, RichText::new(if self.ribbon == Ribbon::Sketch { "◀ Browser" } else { "◀ Objects" }).small()).on_hover_text("Show or hide the left panel: layers, shapes, operations and parts");
            }
        } else {
            ui.toggle_value(&mut self.show_right, RichText::new(if self.ribbon == Ribbon::Sketch { "Sketch card ▶" } else { "Properties ▶" }).small())
                .on_hover_text("Show or hide the right panel: sheet & machine, the selection's size and settings, the operation editor");
        }
    }

    fn ribbon_ui(&mut self, ui: &mut egui::Ui) {
        if self.narrow(ui.ctx()) {
            // Small screen: panel buttons first, then the tabs, swiping sideways if needed.
            egui::ScrollArea::horizontal().id_salt("ribbon_tabs").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // Elsewhere the bottom touch bar has the panel buttons.
                    if self.ribbon == Ribbon::Simulate {
                        self.panel_toggles(ui, false);
                    }
                    self.ribbon_tabs(ui);
                });
            });
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                self.ribbon_tabs(ui);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // The touch bar has these too.
                    if !self.touch_bar_shown(ui.ctx()) {
                        self.panel_toggles(ui, false);
                        self.panel_toggles(ui, true);
                    }
                });
            });
        }
        let y = ui.cursor().top() + 1.0;
        ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.5, tab_color(self.ribbon)));
        ui.add_space(4.0);
        // The tool row swipes sideways when it doesn't fit (phones, small windows).
        egui::ScrollArea::horizontal().id_salt("ribbon_tools").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            use crate::sc_ui::group;
            if self.narrow(ui.ctx()) {
                // (On a wide window they're in the bar at the top.)
                if icons::big_button(ui, Icon::Open, "Open", false, "Open project or file (Ctrl+O)").clicked() {
                    self.open_dialog();
                }
                if icons::big_button(ui, Icon::Import, "Import", false, "Import DXF / SVG / image (Ctrl+I) — or drag files onto the window").clicked() {
                    self.import_dialog();
                }
                if icons::big_button(ui, Icon::Save, "Save", false, "Save project (Ctrl+S)").clicked() {
                    self.save(false);
                }
                ui.separator();
            }
            if self.ribbon == Ribbon::Simulate {
                self.twin_ribbon(ui);
                return;
            }
            match self.ribbon {
                Ribbon::Draw => {
                    let select: &[(Tool, Icon, &str, &str)] = &[(Tool::Select, Icon::Select, "Select", "Select & move (V)"), (Tool::Pan, Icon::Pan, "Pan", "Pan view (H, or middle/right drag)")];
                    let draw: &[(Tool, Icon, &str, &str)] = &[
                        (Tool::Line, Icon::Line, "Line", "Line (L)"),
                        (Tool::Polyline, Icon::Polyline, "Polyline", "Polyline (P)"),
                        (Tool::Rect, Icon::Rect, "Rectangle", "Rectangle (R)"),
                        (Tool::Circle, Icon::Circle, "Circle", "Circle (C)"),
                        (Tool::Arc, Icon::Arc, "Arc", "Arc through 3 points, round a centre, or tangent to a line's end (A)"),
                        (Tool::Spline, Icon::Spline, "Spline", "A smooth curve through the points you click"),
                        (Tool::Polygon, Icon::Polygon, "Polygon", "Polygon (G)"),
                        (Tool::Star, Icon::Star, "Star", "Star (S)"),
                        (Tool::Slot, Icon::Slot, "Slot", "Slot (K)"),
                        (Tool::Ellipse, Icon::Ellipse, "Ellipse", "Ellipse (E)"),
                        (Tool::Text, Icon::Text, "Text", "Text from any system font (T)"),
                    ];
                    let edit: &[(Tool, Icon, &str, &str)] = &[(Tool::Trim, Icon::Scissors, "Trim", "Trim lines/arcs back to where they cross (X)"), (Tool::Measure, Icon::Measure, "Measure", "Measure distance (M)")];
                    for (name, tools) in [("Select", select), ("Draw", draw), ("Edit", edit)] {
                        group(ui, name, false, |ui| {
                            for &(t, i, l, tip) in tools {
                                if icons::big_button(ui, i, l, self.tool == t, tip).clicked() {
                                    self.set_tool(t);
                                }
                            }
                        });
                    }
                    group(ui, "Make", false, |ui| {
                        if icons::big_button(ui, Icon::Import, "Import", false, "Import DXF / SVG / image (Ctrl+I) — or drag files onto the window").clicked() {
                            self.import_dialog();
                        }
                        if icons::big_button(ui, Icon::Image, "Trace", false, "Trace an image into cut paths").clicked() {
                            self.pick_file(crate::files::Pick::Trace, &[("Images", crate::files::IMAGES)]);
                        }
                        self.make_menu(ui);
                    });
                }
                Ribbon::Sketch => self.sketch_ribbon(ui),
                Ribbon::Modify => self.modify_ribbon(ui),
                Ribbon::Cam => {
                    group(ui, "Job", false, |ui| {
                    // In the order a job goes: settings, nest, check, watch it, save the file.
                    if icons::big_button(ui, Icon::Sliders, "Cut settings", self.left_tab == LeftTab::Operations && self.show_left, "This job's cut settings: cut chart (amps, speed, kerf), leads, hole sizes").clicked() {
                        self.left_tab = LeftTab::Operations;
                        self.show_left = true;
                        if self.selected_op.is_none_or(|i| i >= self.doc.operations.len()) {
                            self.selected_op = if self.doc.operations.is_empty() { None } else { Some(0) };
                        }
                    }
                    if icons::big_button(ui, Icon::Nest, "Nest", self.dialogs.nest_open, "Fit the parts (and copies) onto the sheet").clicked() {
                        self.dialogs.nest_open = true;
                    }
                    if icons::big_button(ui, Icon::Check, "Check", self.dialogs.check_open, "Look for problems: parts off the sheet, wrong cut chart, open paths, duplicates…").clicked() {
                        self.dialogs.check_open = true;
                        self.dialogs.check_results = crate::dialogs::design_check(self);
                        self.dialogs.check_gen = self.tp_gen;
                    }
                    let playing = self.sim.active && self.sim.playing;
                    if icons::big_button(ui, if playing { Icon::Pause } else { Icon::Play }, "Preview cut", self.sim.active, "Watch the torch run the job on the drawing (Space). The 3D machine is on the Simulate tab.").clicked() {
                        if !self.sim.active {
                            self.sim.active = true;
                            self.sim.t = 0.0;
                            self.sim.playing = true;
                            self.show_toolpath = true;
                        } else {
                            self.sim.playing = !self.sim.playing;
                        }
                    }
                    // The one that makes the file: stands out.
                    if icons::primary_button(ui, Icon::Save, &self.save_label(), "Check the job and write the G-code file for your table").clicked() {
                        self.save_gcode_dialog();
                    }
                    });
                    group(ui, "Show", false, |ui| {
                    if icons::big_button(ui, Icon::Toolpath, "Show path", self.show_toolpath, "Show the cut paths, leads and pierces").clicked() {
                        self.show_toolpath = !self.show_toolpath;
                    }
                    if icons::big_button(ui, Icon::Fit, "Metal", self.show_metal, "Preview the finished part as solid metal").clicked() {
                        self.show_metal = !self.show_metal;
                    }
                    if icons::big_button(ui, Icon::Circle, "Holes", self.show_holes, "Hole preview: rings every small hole with its size and how it will be cut (pilot, mark, slow cut…)").clicked() {
                        self.show_holes = !self.show_holes;
                        if self.show_holes {
                            self.refresh_toolpath();
                            let n = self.toolpath.as_ref().map(|t| t.holes.len()).unwrap_or(0);
                            self.status(format!("Hole preview: {n} small hole(s). Change how sizes are handled in Operations ▸ Hole size groups"));
                        }
                    }
                    if icons::big_button(ui, Icon::Line, "Start pt", self.tool == Tool::StartPoint, "Pick where each cut starts (pierce location)").clicked() {
                        self.set_tool(if self.tool == Tool::StartPoint { Tool::Select } else { Tool::StartPoint });
                        self.show_toolpath = true;
                    }
                    if icons::big_button(ui, Icon::Gcode, "G-code", self.dialogs.gcode_open, "Show the G-code program (Ctrl+G)").clicked()
                        && let Err(e) = self.show_gcode()
                    {
                        self.error(e);
                    }
                    });
                    group(ui, "Setup", false, |ui| {
                    if icons::big_button(ui, Icon::Machine, "Machine", self.dialogs.machine_open, "Your table: size, Z/THC, post, probing").clicked() {
                        self.dialogs.machine_open = true;
                    }
                    if icons::big_button(ui, Icon::Gcode, "Posts", self.dialogs.post_open, "Edit post-processors (advanced)").clicked() {
                        self.dialogs.post_open = true;
                    }
                    if icons::big_button(ui, Icon::Gear, "Cut charts", self.dialogs.tools_open, "Your library of cut chart entries (amps, speed, kerf per material and thickness)").clicked() {
                        self.dialogs.tools_open = true;
                    }
                    if icons::big_button(ui, Icon::Measure, "Tuning", self.dialogs.tune.open, "Test cuts on scrap that find your real speed, cut height, pierce delay and kerf").clicked() {
                        self.dialogs.tune.open = true;
                    }
                    });
                }
                Ribbon::Simulate => {}
            }
        });
        });
    }

    /// Make a part: every maker and generator, with what it's for.
    fn make_menu(&mut self, ui: &mut egui::Ui) {
        let b = icons::big_button(ui, Icon::Gear, "Make a part ▾", false, "Ready-made parts: signs, monograms, flanges, gussets, brackets, gears, patterns, scripts…");
        egui::Popup::menu(&b).width(330.0).show(|ui| {
            egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                let row = |ui: &mut egui::Ui, icon: Icon, name: &str, what: &str| -> bool {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 27.0), egui::Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, 4.0, theme::PANEL_HI);
                    }
                    icons::paint(ui.painter(), egui::Rect::from_center_size(rect.left_center() + egui::vec2(15.0, 0.0), egui::vec2(21.0, 21.0)), icon, theme::ACCENT);
                    ui.painter().text(rect.left_center() + egui::vec2(32.0, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(13.0), theme::TEXT);
                    ui.painter().text(rect.left_center() + egui::vec2(122.0, 0.0), egui::Align2::LEFT_CENTER, what, egui::FontId::proportional(11.5), theme::TEXT_DIM);
                    if resp.clicked() {
                        ui.close();
                    }
                    resp.clicked()
                };
                theme::section_label(ui, "Signs and art");
                if row(ui, Icon::Text, "Sign", "Text cut from a plate, or joined letters") {
                    self.ensure_fonts();
                    self.makers.one_open(|m| &mut m.sign_open);
                }
                if row(ui, Icon::Circle, "Monogram", "Big initial in a ring with a name") {
                    self.ensure_fonts();
                    self.makers.one_open(|m| &mut m.mono_open);
                }
                if row(ui, Icon::Arc, "Text on curve", "Follows the selected line or arc") {
                    self.makers.one_open(|m| &mut m.path_open);
                }
                if row(ui, Icon::Offset, "Stacked layers", "Selected art as 2-3 bolted layers") {
                    self.makers.one_open(|m| &mut m.stack_open);
                }
                let mut gen_row = |ui: &mut egui::Ui, icon: Icon, name: &str, what: &str| {
                    if row(ui, icon, name, what) {
                        self.dialogs.generator_open = true;
                        self.dialogs.generator.kind = name.to_string();
                    }
                };
                gen_row(ui, Icon::Star, "Mandala", "Round repeating pattern");
                theme::section_label(ui, "Metal parts");
                gen_row(ui, Icon::Circle, "Flange", "Ring with a bolt pattern");
                gen_row(ui, Icon::Polygon, "Gusset", "Corner brace");
                gen_row(ui, Icon::Rect, "Bracket", "Plate with holes and slots");
                gen_row(ui, Icon::Gear, "Gear", "Spur gear by teeth and pitch");
                gen_row(ui, Icon::Gear, "Sprocket", "For roller chain");
                gen_row(ui, Icon::Circle, "Bolt circle", "Just the holes");
                theme::section_label(ui, "Patterns and tests");
                gen_row(ui, Icon::Measure, "Kerf test", "Measure your real cut width");
                if row(ui, Icon::Array, "Pattern fill", "Fill the selected shape with holes") {
                    self.dialogs.pattern_open = true;
                }
                if row(ui, Icon::Gcode, "Script", "Art from a few lines of code") {
                    self.dialogs.script_open = true;
                }
            });
        });
    }

    /// Modify: nodes and repairs first, then moving, combining and the plasma extras.
    fn modify_ribbon(&mut self, ui: &mut egui::Ui) {
        use crate::sc_ui::group;
        group(ui, "Nodes", false, |ui| {
        if icons::big_button(ui, Icon::Nodes, "Edit nodes", self.tool == Tool::Points, "Click a shape to see its nodes, then drag, delete, join or bend them. Right-click for more (N)").clicked() {
            self.set_tool(Tool::Points);
        }
        if icons::big_button(ui, Icon::Select, "Move shapes", self.tool == Tool::Select, "Select, move, scale and turn whole shapes (V)").clicked() {
            self.set_tool(Tool::Select);
        }
        if icons::big_button(ui, Icon::Inspect, "Find problems", self.nodes.problems.is_some(), "Track down little loops, specks, spikes, doubled nodes and gaps, and fix them with a click").clicked() {
            if self.nodes.problems.is_some() && self.tool == Tool::Points {
                self.nodes.problems = None;
            } else {
                self.start_problems();
            }
        }
        if icons::big_button(ui, Icon::Scissors, "Trim", self.tool == Tool::Trim, "Trim lines/arcs back to where they cross (X)").clicked() {
            self.set_tool(Tool::Trim);
        }
        });
        let has = !self.sel.is_empty();
        group(ui, "Change shapes", false, |ui| {
        ui.add_enabled_ui(has, |ui| {
            if icons::big_button(ui, Icon::Rotate, "Rotate 90", false, "Rotate selection 90° CCW (Ctrl+R)").clicked() {
                self.rotate_selection(90.0);
            }
            if icons::big_button(ui, Icon::Mirror, "Mirror H", false, "Mirror left/right").clicked() {
                self.mirror_selection(true);
            }
            if icons::big_button(ui, Icon::Mirror, "Mirror V", false, "Mirror top/bottom").clicked() {
                self.mirror_selection(false);
            }
            if icons::big_button(ui, Icon::Array, "Array", false, "Linear / grid / circular copies").clicked() {
                self.dialogs.array_open = true;
            }
            if icons::big_button(ui, Icon::Offset, "Offset", false, "Offset outlines in or out").clicked() {
                self.dialogs.offset_open = true;
            }
            if icons::big_button(ui, Icon::Polygon, "Corners", false, "Fillet / chamfer every corner, simplify dense paths").clicked() {
                self.dialogs.corner_open = true;
            }
        });
        });
        group(ui, "Combine", false, |ui| {
        let b = icons::big_button(ui, Icon::Union, "Combine ▾", false, "Union, subtract, intersect, weld, join, explode, remove duplicates");
        egui::Popup::menu(&b).show(|ui| {
            use sheetforge_core::geom::BoolOp;
            let two = self.sel.len() >= 2;
            let item = |ui: &mut egui::Ui, on: bool, label: &str, tip: &str| ui.add_enabled(on, egui::Button::new(label)).on_hover_text(tip).on_disabled_hover_text(format!("{tip}\n\nSelect the shapes first")).clicked();
            if item(ui, two, "Union", "Merge closed shapes into one") {
                self.boolean_selection(BoolOp::Union);
            }
            if item(ui, two, "Subtract", "Cut later shapes out of the first") {
                self.boolean_selection(BoolOp::Subtract);
            }
            if item(ui, two, "Intersect", "Keep the overlap") {
                self.boolean_selection(BoolOp::Intersect);
            }
            if item(ui, two, "Weld overlaps", "Merge overlapping shapes (script letters, layered art) so overlaps aren't cut through") {
                self.weld_selection();
            }
            ui.separator();
            if item(ui, has, "Join open paths", "Join open paths whose ends touch") {
                self.join_selection(0.1);
            }
            if item(ui, has, "Explode", "Split into separate shapes") {
                self.explode_selection();
            }
            if item(ui, has, "Remove duplicates", "Remove shapes stacked on top of identical ones (they'd be cut twice)") {
                let ids = self.sel.clone();
                self.checkpoint();
                let n = self.doc.remove_duplicates(&ids);
                self.sel.retain(|id| self.doc.entity(*id).is_some());
                self.status(format!("Removed {n} duplicate shape(s)"));
            }
        });
        ui.add_enabled_ui(has, |ui| {
            if icons::big_button(ui, Icon::Offset, "Plate", false, "Backing plate: one solid outline around the selected art").clicked() {
                self.dialogs.plate_open = true;
            }
            if icons::big_button(ui, Icon::Bridge, "Bridges", false, "Add stencil bridges so floating centres stay attached").clicked() {
                self.dialogs.bridge_open = true;
            }
            if icons::big_button(ui, Icon::Fit, "To origin", false, "Move selection to the sheet corner").clicked() {
                self.align_selection("origin");
            }
            if icons::big_button(ui, Icon::Fit, "Center", false, "Center selection on the sheet").clicked() {
                self.align_selection("center");
            }
        });
        });
    }

    fn tool_options_ui(&mut self, ui: &mut egui::Ui) {
        if self.node_mode() && !self.narrow(ui.ctx()) {
            self.node_bar(ui);
            return;
        }
        let u = self.doc.units;
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.tool.label()).strong().color(theme::ACCENT));
            ui.separator();
            if matches!(self.tool, Tool::Rect | Tool::Circle | Tool::Arc) && self.tool_kinds(ui) {
                ui.separator();
            }
            let hint = self.tool_hint();
            let o = &mut self.tool_opts;
            match self.tool {
                Tool::Rect if o.rect_by != RectBy::Side => {
                    len_edit(ui, "W", &mut o.exact_a, u);
                    len_edit(ui, "H", &mut o.exact_b, u);
                    len_edit(ui, "Corner R", &mut o.corner_radius, u);
                }
                Tool::Circle if o.circle_by != CircleBy::ThreePoints => {
                    len_edit(ui, "Ø", &mut o.exact_a, u);
                }
                Tool::Line => {
                    len_edit(ui, "Length", &mut o.exact_a, u);
                }
                Tool::Polygon => {
                    ui.label("Sides");
                    ui.add(egui::DragValue::new(&mut o.sides).range(3..=64));
                    len_edit(ui, "R", &mut o.exact_a, u);
                }
                Tool::Star => {
                    ui.label("Points");
                    ui.add(egui::DragValue::new(&mut o.star_points).range(2..=64));
                    ui.label("Inner ratio");
                    ui.add(egui::DragValue::new(&mut o.star_ratio).range(0.05..=0.95).speed(0.01));
                    len_edit(ui, "R", &mut o.exact_a, u);
                }
                Tool::Slot => {
                    len_edit(ui, "Width", &mut o.slot_width, u);
                }
                Tool::Text => {
                    ui.label("Text");
                    ui.add(egui::TextEdit::singleline(&mut o.text.text).desired_width(160.0));
                    len_edit(ui, "Cap height", &mut o.text.size, u);
                    if let Some(f) = &self.fonts {
                        font_combo(ui, "tool_font", &mut o.text.family, f);
                    }
                    ui.checkbox(&mut o.text.bold, "Bold");
                }
                _ => {}
            }
            if matches!(self.tool, Tool::Rect | Tool::Circle | Tool::Line | Tool::Polygon | Tool::Star) {
                ui.label(RichText::new("0 = free").small().color(theme::TEXT_DIM));
                ui.separator();
            }
            let hint = if self.ribbon == Ribbon::Sketch && self.tool == Tool::Select { "Press New sketch or pick a drawing tool to start one · double-click a sketch to open it".into() } else { hint };
            ui.add(egui::Label::new(RichText::new(hint).color(theme::TEXT)).truncate());
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        if self.narrow(ui.ctx()) {
            // Too much for a phone's width: the message on its own line, the rest swipes sideways.
            let (msg, _) = &self.status_msg;
            ui.add(egui::Label::new(RichText::new(msg.clone()).small()).truncate());
            egui::ScrollArea::horizontal().id_salt("status_scroll").show(ui, |ui| self.status_row(ui));
        } else {
            self.status_row(ui);
        }
    }

    fn status_row(&mut self, ui: &mut egui::Ui) {
        let u = self.doc.units;
        ui.horizontal(|ui| {
            ui.label(RichText::new({
                let at = self.ix.cursor - self.sketch_zero();
                format!("X {:>9}  Y {:>9} {}", u.fmt(at.x), u.fmt(at.y), u.suffix())
            }).monospace().color(theme::TEXT_DIM));
            ui.separator();
            ui.toggle_value(&mut self.snap_points, "Snap");
            ui.toggle_value(&mut self.snap_grid, "Grid");
            len_edit(ui, "", &mut self.grid_size, u);
            ui.separator();
            egui::ComboBox::from_id_salt("units").width(60.0).selected_text(u.suffix()).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.doc.units, Units::Inch, "inch");
                ui.selectable_value(&mut self.doc.units, Units::Mm, "mm");
            });
            ui.separator();
            if let Some(tp) = &self.toolpath {
                let m = self.machine();
                let st = tp.stats(&self.doc, m.rapid, m.touch_off_time());
                ui.label(RichText::new(format!(
                    "{} pierces · cut {} {} · ≈ {}",
                    st.pierces,
                    u.fmt(st.cut_length),
                    u.suffix(),
                    sheetforge_core::util::fmt_duration(st.seconds)
                )));
                if !tp.warnings.is_empty() {
                    ui.label(RichText::new(format!("⚠ {}", tp.warnings.len())).color(theme::WARN)).on_hover_text(tp.warning_texts().join("\n"));
                }
                // Say what kind of change it is when there's only one kind.
                let chip = {
                    use sheetforge_core::cam::AdjustKind as K;
                    let n = tp.adjusted.len();
                    let one = |k: fn(&K) -> bool| tp.adjusted.iter().all(|a| k(&a.kind));
                    if one(|k| matches!(k, K::Undersize)) {
                        format!("⚑ {n} pilot hole{}", if n == 1 { "" } else { "s" })
                    } else if one(|k| matches!(k, K::Marked)) {
                        format!("⚑ {n} drill mark{}", if n == 1 { "" } else { "s" })
                    } else {
                        format!("⚑ {n} small detail{} adjusted", if n == 1 { "" } else { "s" })
                    }
                };
                if !tp.adjusted.is_empty() && ui.add(egui::Button::new(RichText::new(chip).color(theme::WARN)).small()).on_hover_text("Details too small for a normal cut — click for the list").clicked() {
                    self.dialogs.adjust_open = true;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.dialogs.log.is_empty() && ui.small_button(format!("Log ({})", self.dialogs.log.len())).clicked() {
                    self.dialogs.log_open = !self.dialogs.log_open;
                }
                let (msg, t) = &self.status_msg;
                let age = self.time - t;
                if age < 3.0 {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(3.05 - age.max(0.0)));
                }
                // A problem keeps its colour until something else is said.
                let col = if msg.starts_with('⚠') { theme::WARN } else if age < 3.0 { theme::TEXT } else { theme::TEXT_DIM };
                ui.add(egui::Label::new(RichText::new(msg).color(col)).truncate()).on_hover_text(msg);
            });
        });
    }

    /// Phones, tablets and touch screens of any size (a finger has no Shift or Delete key).
    pub fn touch_bar_shown(&self, ctx: &egui::Context) -> bool {
        (self.narrow(ctx) || self.ix.touch) && self.ribbon != Ribbon::Simulate
    }

    /// Delete what's picked: sketch lines in a sketch, nodes in Modify, else whole shapes.
    fn delete_picked(&mut self) {
        if self.sketch_edit.is_some() {
            self.node_delete();
        } else if self.node_mode() && !self.nodes.sel.is_empty() {
            self.node_op(crate::node_edit::NodeOp::Delete);
        } else {
            self.delete_selection();
        }
    }

    /// Big buttons along the bottom edge, where thumbs reach.
    fn touch_bar(&mut self, ui: &mut egui::Ui) {
        // Side by side when there's room; on a small screen one panel at a time lies over the drawing.
        let one_panel = self.small_screen;
        egui::ScrollArea::horizontal().id_salt("touchbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if icons::big_button(ui, Icon::PanelLeft, "Objects", self.show_left, "Layers, shapes, operations and parts").clicked() {
                    self.show_left = !self.show_left;
                    self.show_right &= !one_panel;
                }
                // A box picks shapes, or nodes while editing them.
                let nodes = self.node_mode();
                let box_mode = self.ix.touch_box && (self.tool == Tool::Select || nodes);
                if icons::big_button(ui, Icon::Select, "Select", self.tool == Tool::Select && !box_mode, "Tap a shape to pick it, drag it to move it. Drag empty space to pan; pinch to zoom; press and hold for more.").clicked() {
                    self.set_tool(Tool::Select);
                    self.ix.touch_box = false;
                }
                if self.ix.touch && icons::big_button(ui, Icon::BoxSelect, "Box", box_mode, "Drag on empty space to select everything inside a box (instead of panning)").clicked() {
                    if !nodes {
                        self.set_tool(Tool::Select);
                    }
                    self.ix.touch_box = !box_mode;
                }
                if icons::big_button(ui, Icon::Pan, "Pan", self.tool == Tool::Pan, "Drag anywhere to move the view").clicked() {
                    self.set_tool(Tool::Pan);
                }
                if icons::big_button(ui, Icon::Fit, "Fit", false, "Zoom to show everything").clicked() {
                    self.zoom_extents();
                }
                ui.add_enabled_ui(!self.undo.is_empty(), |ui| {
                    if icons::big_button(ui, Icon::Undo, "Undo", false, "Undo").clicked() {
                        self.do_undo();
                    }
                });
                ui.add_enabled_ui(!self.redo.is_empty(), |ui| {
                    if icons::big_button(ui, Icon::Redo, "Redo", false, "Redo").clicked() {
                        self.do_redo();
                    }
                });
                let picked = if self.sketch_edit.is_some() { !self.node.sel.is_empty() } else { !self.sel.is_empty() };
                ui.add_enabled_ui(picked, |ui| {
                    if icons::big_button(ui, Icon::Trash, "Delete", false, "Delete what's picked").clicked() {
                        self.delete_picked();
                    }
                });
                if icons::big_button(ui, Icon::PanelRight, "Properties", self.show_right, "Sheet & machine, the selection's size and settings, the operation editor").clicked() {
                    self.show_right = !self.show_right;
                    self.show_left &= !one_panel;
                }
            });
        });
    }

    /// On a small screen a side panel slides over the drawing instead of squeezing it.
    fn drawer(&mut self, ctx: &egui::Context, area: egui::Rect, left: bool) {
        let w = (area.width() * 0.92).min(360.0);
        let r = if left {
            egui::Rect::from_min_size(area.min, egui::vec2(w, area.height()))
        } else {
            egui::Rect::from_min_size(egui::pos2(area.max.x - w, area.min.y), egui::vec2(w, area.height()))
        };
        let mut close = false;
        egui::Area::new(egui::Id::NULL.with(if left { "drawer_left" } else { "drawer_right" }))
            .order(egui::Order::Middle)
            .fixed_pos(r.min)
            .constrain(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .stroke(egui::Stroke::new(1.0, theme::BORDER))
                    .inner_margin(8)
                    .shadow(egui::Shadow { offset: [0, 0], blur: 16, spread: 0, color: egui::Color32::from_black_alpha(140) })
                    .show(ui, |ui| {
                        let inner = egui::vec2(r.width() - 16.0, r.height() - 16.0);
                        ui.set_min_size(inner);
                        ui.set_max_size(inner);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if left { "Objects" } else { "Properties" }).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new(RichText::new("✕").size(16.0)).min_size(egui::vec2(36.0, 30.0))).on_hover_text("Close").clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.separator();
                        if left {
                            crate::panels::left_panel(self, ui);
                        } else if self.ribbon == Ribbon::Simulate {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.twin_side_panel(ui));
                        } else {
                            crate::panels::right_panel(self, ui);
                        }
                    });
            });
        if close {
            if left {
                self.show_left = false;
            } else {
                self.show_right = false;
            }
        }
    }

    /// Fingers need bigger targets: roomier buttons and spacing once a touch screen is used.
    fn touch_style(&mut self, ctx: &egui::Context) {
        if !self.ix.touch || self.touch_styled {
            return;
        }
        self.touch_styled = true;
        ctx.all_styles_mut(|s| {
            s.spacing.interact_size.y = s.spacing.interact_size.y.max(30.0);
            s.spacing.button_padding = egui::vec2(10.0, 6.0);
            s.spacing.item_spacing = egui::vec2(8.0, 7.0);
            s.spacing.icon_width = 18.0;
            s.spacing.icon_width_inner = 10.0;
            s.spacing.scroll.bar_width = 12.0;
            s.spacing.combo_height = 440.0;
        });
    }

    /// A small screen (phone or small tablet): folds panels away and keeps popups out of the way.
    /// Touch spacing makes the panels wider, so a tablet needs more room before they fit.
    pub fn narrow(&self, ctx: &egui::Context) -> bool {
        ctx.content_rect().width() < if self.ix.touch { 1100.0 } else { 900.0 }
    }

    fn sim_bar(&mut self, ui: &mut egui::Ui) {
        let Some(plan) = &self.sim_plan else { return };
        let total = plan.total;
        let (_, cut, _) = plan.at(self.sim.t);
        let ncuts = self.toolpath.as_ref().map(|t| t.cuts.len()).unwrap_or(0);
        ui.horizontal(|ui| {
            let r = 18.0;
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(r + 8.0, r + 8.0), egui::Sense::click());
            icons::paint(ui.painter(), rect, if self.sim.playing { Icon::Pause } else { Icon::Play }, theme::ACCENT);
            if resp.clicked() {
                if self.sim.t >= total {
                    self.sim.t = 0.0;
                }
                self.sim.playing = !self.sim.playing;
            }
            ui.add(egui::Slider::new(&mut self.sim.t, 0.0..=total.max(0.01)).show_value(false).trailing_fill(true));
            ui.label(format!(
                "{} / {}   cut {}/{}",
                sheetforge_core::util::fmt_duration(self.sim.t),
                sheetforge_core::util::fmt_duration(total),
                (cut + 1).min(ncuts),
                ncuts
            ));
            ui.label("Speed");
            ui.add(egui::DragValue::new(&mut self.sim.speed).range(0.25..=500.0).speed(0.2).suffix("×"));
            if ui.button("Close").clicked() {
                self.sim.active = false;
                self.sim.playing = false;
            }
        });
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New (Ctrl+N)").clicked() {
                    self.guard(Pending::New);
                }
                if ui.button("Open… (Ctrl+O)").clicked() {
                    self.open_dialog();
                }
                if ui.button("Import… (Ctrl+I)").clicked() {
                    self.import_dialog();
                }
                // A browser can't reopen files by path: no recent list there.
                let recent = if crate::files::WEB { vec![] } else { self.recent.clone() };
                ui.add_enabled_ui(!recent.is_empty(), |ui| {
                    ui.menu_button("Open recent", |ui| {
                        for r in recent {
                            let name = Path::new(&r).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(r.clone());
                            if ui.button(name).on_hover_text(&r).clicked() {
                                self.open_path(Path::new(&r));
                            }
                        }
                    });
                });
                ui.separator();
                if ui.button("Save (Ctrl+S)").clicked() {
                    self.save(false);
                }
                if ui.button("Save as… (Ctrl+Shift+S)").clicked() {
                    self.save(true);
                }
                ui.separator();
                if ui.button("Place reference image…").on_hover_text("A picture behind the drawing to trace over by hand").clicked() {
                    self.pick_file(crate::files::Pick::Underlay, &[("Images", crate::files::IMAGES)]);
                }
                ui.separator();
                if ui.button("Export DXF…").clicked() {
                    self.export("dxf");
                }
                if ui.button("Export SVG…").clicked() {
                    self.export("svg");
                }
                if ui.button("Write G-code…").clicked() {
                    self.save_gcode_dialog();
                }
                if ui.button("Export job sheet (HTML)…").clicked() {
                    self.export_job_sheet();
                }
                ui.separator();
                #[cfg(not(target_arch = "wasm32"))]
                ui.menu_button("Inbox folder", |ui| {
                    let mut on = self.inbox.is_some();
                    if ui.checkbox(&mut on, "Import files dropped in the inbox").changed() {
                        self.inbox = if on { Some(default_inbox()) } else { None };
                    }
                    if let Some(dir) = self.inbox.clone() {
                        ui.label(RichText::new(dir.display().to_string()).small().color(theme::TEXT_DIM));
                        if ui.button("Open inbox folder").clicked() {
                            let _ = std::fs::create_dir_all(&dir);
                            let opener = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
                            let _ = std::process::Command::new(opener).arg(&dir).spawn();
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if ui.button("Choose folder…").clicked()
                            && let Some(p) = rfd::FileDialog::new().set_directory(&dir).pick_folder()
                        {
                            self.inbox = Some(p);
                        }
                    }
                    ui.label(RichText::new("The SolidCraft plugin and Fusion add-in drop parts here.").small().color(theme::TEXT_DIM));
                });
                #[cfg(not(target_arch = "wasm32"))]
                {
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        self.guard(Pending::Quit);
                    }
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("Undo (Ctrl+Z)")).clicked() {
                    self.do_undo();
                }
                if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("Redo (Ctrl+Y)")).clicked() {
                    self.do_redo();
                }
                ui.separator();
                if ui.button("Select all (Ctrl+A)").clicked() {
                    self.select_all();
                }
                if ui.button("Duplicate (Ctrl+D)").clicked() {
                    self.duplicate_selection();
                }
                if ui.button("Delete (Del)").clicked() {
                    self.delete_selection();
                }
                ui.separator();
                if ui.button("Group").clicked() {
                    self.group_selection();
                }
                if ui.button("Ungroup").clicked() {
                    self.ungroup_selection();
                }
            });
            ui.menu_button("View", |ui| {
                if ui.button("Zoom to fit (F)").clicked() {
                    self.zoom_extents();
                }
                ui.checkbox(&mut self.show_toolpath, "Show toolpath");
                ui.checkbox(&mut self.show_rapids, "Show rapids");
                ui.checkbox(&mut self.show_order, "Show cut order");
                ui.checkbox(&mut self.show_problems, "Highlight open paths");
                ui.checkbox(&mut self.show_metal, "Metal preview (finished part)");
                if self.gcode_preview.is_some() && ui.button("Clear G-code preview").clicked() {
                    self.gcode_preview = None;
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard shortcuts").clicked() {
                    self.dialogs.help_open = true;
                }
                crate::update::menu(self, ui);
                if ui.button("About SheetForge").clicked() {
                    self.dialogs.about_open = true;
                }
            });
            if self.narrow(ui.ctx()) {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| crate::update::button(self, ui));
                return;
            }
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 3.0;
            if icons::small_button(ui, Icon::Open, false, "Open project or file (Ctrl+O)").clicked() {
                self.open_dialog();
            }
            if icons::small_button(ui, Icon::Save, false, "Save project (Ctrl+S)").clicked() {
                self.save(false);
            }
            let (nu, nr) = (self.undo.len(), self.redo.len());
            ui.add_enabled_ui(nu > 0, |ui| {
                if icons::small_button(ui, Icon::Undo, false, &format!("Undo (Ctrl+Z) · {nu} step(s) back")).clicked() {
                    self.do_undo();
                }
            });
            ui.add_enabled_ui(nr > 0, |ui| {
                if icons::small_button(ui, Icon::Redo, false, "Redo (Ctrl+Y)").clicked() {
                    self.do_redo();
                }
            });
            ui.add_space(10.0);
            // The open drawing, like a tab.
            let name = self.title();
            let name = name.split(" — ").next().unwrap_or("Untitled").to_string();
            let g = ui.painter().layout_no_wrap(name, egui::FontId::proportional(13.0), theme::TEXT);
            let (r, _) = ui.allocate_exact_size(egui::vec2(g.size().x + 24.0, 24.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 4.0, theme::HOVER_BG);
            ui.painter().galley(r.center() - g.size() / 2.0, g, theme::TEXT);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| crate::update::button(self, ui));
        });
    }
}

/// The colour of a tab when it's open: green for Sketch, blue for the rest.
fn tab_color(r: Ribbon) -> egui::Color32 {
    if r == Ribbon::Sketch { theme::SK_FILL } else { theme::PRIMARY }
}

pub fn len_edit(ui: &mut egui::Ui, label: &str, mm: &mut f64, u: Units) -> egui::Response {
    if !label.is_empty() {
        ui.label(label);
    }
    let mut v = u.from_mm(*mm);
    let speed = if u == Units::Inch { 0.005 } else { 0.1 };
    // Typed values can be fractions or carry their own units: 3/8, 1-1/2", 6mm, 0.25in.
    let scale = u.scale();
    let r = ui.add(
        egui::DragValue::new(&mut v)
            .speed(speed)
            .max_decimals(u.decimals())
            .suffix(format!(" {}", u.suffix()))
            .custom_parser(move |t| {
                let t = t.trim().trim_end_matches(" in").trim_end_matches(" mm");
                sheetforge_core::sketch::parse_length(t, scale).map(|mm| mm / scale)
            }),
    );
    if r.changed() && v.is_finite() {
        *mm = u.to_mm(v);
    }
    r
}

/// Ask where to save a program. (Never over a project or drawing: it keeps a G-code extension.)
pub fn gcode_path(title: &str, stem: &str, ext: &str) -> Option<PathBuf> {
    let path = crate::files::save_path(Some(title), &[("G-code", &[ext, "nc", "tap", "ngc", "gcode"])], &format!("{stem}.{ext}"))?;
    let own = ext.to_lowercase();
    let ok = path.extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| ["nc", "tap", "ngc", "gcode", "cnc", "txt", own.as_str()].contains(&e.as_str()));
    if ok {
        return Some(path);
    }
    let mut s = path.into_os_string();
    s.push(format!(".{ext}"));
    Some(PathBuf::from(s))
}

pub fn feed_edit(ui: &mut egui::Ui, mm_min: &mut f64, u: Units) -> egui::Response {
    let mut v = u.from_mm(*mm_min);
    let r = ui.add(egui::DragValue::new(&mut v).speed(1.0).range(0.0..=100000.0).max_decimals(1).suffix(format!(" {}", u.feed_suffix())));
    if r.changed() {
        *mm_min = u.to_mm(v);
    }
    r
}

pub fn font_combo(ui: &mut egui::Ui, id: &str, family: &mut String, fonts: &FontLib) {
    let fid = egui::Id::NULL.with(("font_filter", id));
    egui::ComboBox::from_id_salt(id).width(150.0).selected_text(family.as_str()).height(420.0).show_ui(ui, |ui| {
        let mut filter: String = ui.ctx().data_mut(|d| d.get_temp::<String>(fid)).unwrap_or_default();
        ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Search fonts…").desired_width(180.0));
        ui.ctx().data_mut(|d| d.insert_temp(fid, filter.clone()));
        let f_lc = filter.to_lowercase();
        if f_lc.is_empty() {
            for f in ["Sans", "Serif", "Mono"] {
                ui.selectable_value(family, f.to_string(), f);
            }
            ui.separator();
        }
        for f in fonts.families().iter().filter(|f| f_lc.is_empty() || f.to_lowercase().contains(&f_lc)).take(400) {
            ui.selectable_value(family, f.clone(), f);
        }
    });
}

impl App {
    /// What the app remembers for next time.
    fn settings(&self) -> Settings {
        Settings {
            recent: self.recent.clone(),
            machine: self.doc.machine.clone(),
            units: Some(self.doc.units),
            snap_grid: self.snap_grid,
            snap_points: Some(self.snap_points),
            grid_size: Some(self.grid_size),
            show_rapids: Some(self.show_rapids),
            show_order: self.show_order,
            last_op: self.doc.main_cut_op().cloned(),
            sheet_material: Some(self.doc.sheet.material.clone()),
            sheet_thickness: Some(self.doc.sheet.thickness),
            twin: Some(self.machine().twin),
            inbox: self.inbox.as_ref().map(|p| p.display().to_string()),
            inbox_off: self.inbox.is_none(),
            tuning: self.dialogs.tune.now.clone(),
            update: self.update.memo.clone(),
        }
    }
}

impl App {
    /// Keep a copy of unsaved work, at most once a minute.
    fn autosave_tick(&mut self, ctx: &egui::Context) {
        let Some(slot) = &self.autosave else { return };
        if self.autosaved_doc.as_ref() == Some(&self.doc) {
            return;
        }
        if !self.dirty() || self.doc.entities.is_empty() {
            // Saved by the user, or nothing there: an old copy would only be offered by mistake.
            if self.autosaved_doc.take().is_some() {
                slot.clear();
            }
            return;
        }
        let left = 60.0 - (self.time - self.last_autosave);
        if left > 0.0 {
            // Nothing redraws while the app sits idle, so book the frame this needs.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.1));
            return;
        }
        self.last_autosave = self.time;
        match slot.write(&self.doc) {
            Ok(()) => self.autosaved_doc = Some(self.doc.clone()),
            Err(e) => self.dialogs.log.push(format!("Couldn't autosave: {e}")),
        }
    }

    /// Save the machines and the cut chart if they were changed.
    fn save_library(&mut self) {
        let (machines, tools) = (self.lib.machines != self.lib_saved.0, self.lib.tools != self.lib_saved.1);
        let r = (if machines { self.lib.save_machines() } else { Ok(()) }).and_then(|_| if tools { self.lib.save_tools() } else { Ok(()) });
        if let Err(e) = r {
            self.error(format!("Couldn't save your machines and cut chart: {e}"));
        }
        if machines || tools {
            // (Also when it failed: said once, not every second.)
            self.lib_saved = (self.lib.machines.clone(), self.lib.tools.clone());
        }
    }

    /// Changes to the machines and the cut chart save themselves, once the user has let go of
    /// the value (or left the text box) they're changing.
    fn library_tick(&mut self, ctx: &egui::Context) {
        if (self.lib.machines != self.lib_saved.0 || self.lib.tools != self.lib_saved.1) && !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            self.save_library();
        }
    }

    /// "Recover unsaved work?"
    fn recover_window(&mut self, ctx: &egui::Context) {
        if self.recover.is_empty() {
            return;
        }
        // (which one, get it back or throw it away)
        let mut choice: Option<(usize, bool)> = None;
        egui::Window::new("Recover unsaved work?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label("SheetForge didn't close cleanly. This work wasn't saved:");
            for (i, l) in self.recover.iter().enumerate() {
                ui.horizontal(|ui| {
                    let n = l.doc.entities.len();
                    ui.label(format!("{n} shape{}, {}", if n == 1 { "" } else { "s" }, l.age()));
                    if ui.button(RichText::new("Recover it").strong()).clicked() {
                        choice = Some((i, true));
                    }
                    if ui.button("Discard").clicked() {
                        choice = Some((i, false));
                    }
                });
            }
            if self.recover.len() > 1 {
                ui.label(RichText::new("After you recover one, the rest are offered again next time.").small().color(theme::TEXT_DIM));
            }
        });
        let Some((i, wanted)) = choice else { return };
        let l = self.recover.remove(i);
        if !wanted {
            l.delete();
            return;
        }
        self.replace_doc(l.doc.clone(), None, false);
        // In this window's own file first; only then is the old one let go.
        if self.autosave.as_ref().is_some_and(|s| s.write(&self.doc).is_ok()) {
            self.autosaved_doc = Some(self.doc.clone());
            l.delete();
        }
        self.recover.clear();
        self.zoom_extents();
        self.status("Recovered unsaved work: save it with Ctrl+S".into());
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let st = self.settings();
        eframe::set_value(storage, "settings", &st);
        if crate::files::WEB {
            eframe::set_value(storage, "library", &self.lib);
            // (Not while older work is still being offered back: this would replace it.)
            if self.recover.is_empty() {
                let unsaved = self.dirty() && !self.doc.entities.is_empty();
                storage.set_string("unsaved", if unsaved { crate::autosave::to_text(&self.doc) } else { String::new() });
            }
        }
        self.saved_settings = Some(st);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(batch) = self.input_queue.pop_front() {
            raw.events.extend(batch);
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_library();
        let Some(slot) = self.autosave.take() else { return };
        if self.dirty() && !self.allow_close && !self.doc.entities.is_empty() {
            // Closed without being asked (logout, kill from the taskbar): keep the work for
            // "Recover unsaved work?" next time.
            let _ = slot.write(&self.doc);
        } else {
            // Clean exit: no recovery needed next time.
            slot.close();
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.time = ctx.input(|i| i.time);
        self.autosave_tick(ctx);
        self.library_tick(ctx);
        crate::update::tick(self, ctx);
        // The same for the settings: eframe saves them on the first frame 30 s after the last time.
        if self.saved_settings.as_ref() != Some(&self.settings()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(30_500));
        }
        if self.input_queue.is_empty()
            && let Some((tx, frames)) = self.input_waiter.take()
        {
            if frames == 0 {
                let _ = tx.send(Ok(serde_json::json!({"ok": true})));
            } else {
                self.input_waiter = Some((tx, frames - 1));
                ctx.request_repaint();
            }
        }
        if let Some(rx) = &self.font_rx
            && let Ok(f) = rx.try_recv()
        {
            self.fonts = Some(Arc::new(f));
            self.font_rx = None;
        }
        let dt = ctx.input(|i| i.stable_dt) as f64;
        if self.sim.active && self.sim.playing {
            let total = self.sim_plan.as_ref().map(|p| p.total).unwrap_or(0.0);
            self.sim.t += dt * self.sim.speed;
            if self.sim.t >= total {
                self.sim.t = total;
                self.sim.playing = false;
            }
            ctx.request_repaint_after(ANIM_FRAME);
        }
        crate::control::pump(self, ctx);
        // The watcher thread wakes us when a file lands in the inbox; idle, nothing redraws.
        if let Ok(mut w) = self.inbox_watch.lock()
            && *w != self.inbox
        {
            *w = self.inbox.clone();
        }
        self.poll_inbox();
        if self.inbox.is_some() && !self.inbox_seen.is_empty() {
            // A file is being written: look again in a second to see if it's finished.
            ctx.request_repaint_after(std::time::Duration::from_millis(1100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Closing the window with unsaved work: ask first.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.dirty() && !self.doc.entities.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }
        self.pending_window(&ctx);
        // Only when it changes: every window command asks for another frame, so sending it each
        // time would redraw forever.
        let title = self.title();
        if self.window_title != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
        self.shortcuts(&ctx);
        self.handle_drops(&ctx);
        // The toolpath also feeds the status bar, the job summary and the hole preview: keep it
        // current even when it isn't drawn (not mid-drag, where it would rebuild every frame).
        if self.show_toolpath || self.sim.active || self.show_holes || !ctx.input(|i| i.pointer.any_down()) {
            self.refresh_toolpath();
        }

        self.touch_style(&ctx);
        let narrow = self.narrow(&ctx);
        // Small screen (phone, small tablet, a tablet turned upright): the side panels fold away,
        // and come back as they were when there's room again.
        // (A browser's first frames can come before the page has its real size.)
        if ctx.content_rect().height() > 200.0 {
            self.layout_checked = true;
            if narrow != self.small_screen {
                if narrow {
                    self.wide_panels = (self.show_left, self.show_right);
                    (self.show_left, self.show_right) = (false, false);
                } else {
                    (self.show_left, self.show_right) = self.wide_panels;
                }
                self.small_screen = narrow;
            }
        }
        egui::Panel::top("menubar").frame(egui::Frame::new().fill(theme::PANEL_LO).inner_margin(egui::Margin::symmetric(6, 2))).show(ui, |ui| {
            self.menu_bar(ui);
        });
        egui::Panel::top("ribbon").frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(8, 6))).show(ui, |ui| {
            self.ribbon_ui(ui);
        });
        if self.ribbon == Ribbon::Simulate {
            // The Simulate workspace: 3D twin, timeline, program listing.
            egui::Panel::bottom("status").frame(egui::Frame::new().fill(theme::PANEL_LO).inner_margin(egui::Margin::symmetric(8, 3))).show(ui, |ui| {
                self.status_bar(ui);
            });
            egui::Panel::bottom("twintime").frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(10, 6))).show(ui, |ui| {
                self.twin_timeline(ui);
            });
            if self.show_right && !narrow {
                egui::Panel::right("twinright").resizable(true).default_size(330.0).frame(egui::Frame::new().fill(theme::PANEL).inner_margin(8)).show(ui, |ui| {
                    self.twin_side_panel(ui);
                });
            }
            egui::CentralPanel::no_frame().show(ui, |ui| {
                self.twin_view(ui);
                if narrow && self.show_right {
                    let r = ui.max_rect();
                    self.drawer(&ctx, r, false);
                }
            });
            crate::dialogs::show(self, &ctx);
            crate::update::show(self, &ctx);
            return;
        }
        if self.sketch_edit.is_some() {
            if self.sketch_edit.and_then(|id| self.doc.entity(id)).is_none() {
                self.sketch_edit = None;
            } else if narrow {
                // Always there while a sketch is open, so the drawing doesn't jump as tools change.
                egui::Panel::top("sketchstrip").exact_size(32.0).frame(egui::Frame::new().fill(theme::PANEL_HI).inner_margin(egui::Margin::symmetric(10, 4))).show(ui, |ui| {
                    self.sketch_strip(ui);
                });
            }
        }
        // On a wide window it's always there, so the drawing stays put when tools change.
        self.hint_in_strip = self.sketch_edit.is_some() || !narrow;
        // On the Sketch tab the browser and the sketch card float over the drawing instead.
        let floating = self.ribbon == Ribbon::Sketch && !narrow;
        if self.sketch_edit.is_none() && !floating && (!narrow || !matches!(self.tool, Tool::Select | Tool::Pan | Tool::Points)) {
            egui::Panel::top("toolopts").exact_size(32.0).frame(egui::Frame::new().fill(theme::PANEL_HI).inner_margin(egui::Margin::symmetric(10, 4))).show(ui, |ui| {
                self.tool_options_ui(ui);
            });
        }
        if self.touch_bar_shown(&ctx) {
            egui::Panel::bottom("touchbar").frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(4, 3))).show(ui, |ui| {
                self.touch_bar(ui);
            });
        }
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(theme::PANEL_LO).inner_margin(egui::Margin::symmetric(8, 3))).show(ui, |ui| {
            self.status_bar(ui);
        });
        if self.sim.active {
            egui::Panel::bottom("simbar").frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(10, 4))).show(ui, |ui| {
                self.sim_bar(ui);
            });
        }
        if self.ribbon == Ribbon::Modify && !narrow {
            egui::Panel::left("toolstrip").exact_size(44.0).resizable(false).frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin::symmetric(4, 6))).show(ui, |ui| self.tool_strip(ui));
        }
        if self.show_left && !narrow && !floating {
            egui::Panel::left("left").resizable(true).default_size(250.0).frame(egui::Frame::new().fill(theme::PANEL).inner_margin(8)).show(ui, |ui| {
                crate::panels::left_panel(self, ui);
            });
        }
        if self.show_right && !narrow && !floating {
            egui::Panel::right("right").resizable(true).default_size(290.0).frame(egui::Frame::new().fill(theme::PANEL).inner_margin(8)).show(ui, |ui| {
                crate::panels::right_panel(self, ui);
            });
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let room = ui.max_rect();
            self.canvas_ui(ui);
            if floating {
                self.sketch_cards(&ctx, room);
            }
            if self.doc.entities.is_empty() && !floating && self.tool == Tool::Select && self.gcode_preview.is_none() {
                self.welcome_card(ui);
            }
            if let Some(g) = &self.gcode_preview {
                crate::panels::draw_gcode_preview(&self.view, ui.painter(), g);
                let mut close = false;
                egui::Area::new(egui::Id::unique("nc_preview")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, if self.touch_bar_shown(&ctx) { -108.0 } else { -46.0 }]).show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Showing an opened G-code file (purple). It isn't part of the drawing.");
                            close = ui.button("Stop showing it").clicked();
                        });
                    });
                });
                if close {
                    self.gcode_preview = None;
                }
            }
            if narrow && (self.show_left || self.show_right) {
                let r = ui.max_rect();
                self.drawer(&ctx, r, self.show_left);
            }
        });
        crate::dialogs::show(self, &ctx);
        self.params_window(&ctx);
        self.report_window(&ctx);
        self.recover_window(&ctx);
        crate::update::show(self, &ctx);
    }
}

/// The parts of the drawing a toolpath depends on: shapes, operations, layers (cut / ref /
/// hidden), the sheet (thickness, size, count, units) and the machine.
#[derive(Clone, PartialEq)]
struct TpSource {
    entities: Vec<Shared<Entity>>,
    operations: Vec<Operation>,
    layers: Vec<sheetforge_core::doc::Layer>,
    sheet: sheetforge_core::doc::Sheet,
    sheet_count: usize,
    units: Units,
    machine: String,
}

impl TpSource {
    fn of(d: &Document) -> TpSource {
        TpSource { entities: d.entities.clone(), operations: d.operations.clone(), layers: d.layers.clone(), sheet: d.sheet.clone(), sheet_count: d.sheet_count, units: d.units, machine: d.machine.clone() }
    }
    fn matches(&self, d: &Document) -> bool {
        self.entities == d.entities && self.operations == d.operations && self.layers == d.layers && self.sheet == d.sheet && self.sheet_count == d.sheet_count && self.units == d.units && self.machine == d.machine
    }
}
