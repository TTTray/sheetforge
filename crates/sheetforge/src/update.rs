//! The Update button. At every start, and once a day while the app stays open, a background
//! thread asks GitHub for the newest release. If it's newer than this copy, a blue "Update to
//! 0.3.0" button shows at the top right. It opens a window with what's new, and "Update now"
//! downloads the new version, checks it, puts it in place of this one and offers a restart.
//!
//! The button, the choices and the way a download is checked follow SolidCraft's updater.
//!
//! Asking for the newest release is the only thing sent: nothing about the user, the computer or
//! the drawing. A check that fails (offline, GitHub busy) says nothing and is tried again later.
//! A copy that was just compiled (run from `target/`) never checks by itself, and neither does
//! any copy started with `SHEETFORGE_UPDATE_CHECK=0`. The web version updates itself through its
//! service worker, so it has no button.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use crate::app::{App, Pending};
use crate::theme;
use egui::RichText;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

/// This copy's version. (`SHEETFORGE_VERSION` at build time makes a copy that calls itself
/// something else: that's how updating is tried out against a real release.)
pub const VERSION: &str = match option_env!("SHEETFORGE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

const LATEST: &str = "https://api.github.com/repos/TTTray/sheetforge/releases/latest";
const PAGE: &str = "https://github.com/TTTray/sheetforge/releases/latest";
/// Everything a release names has to be here.
const RELEASES: &str = "https://github.com/TTTray/sheetforge/releases/";
/// The checksums that come with every release.
const SUMS: &str = "SHA256SUMS.txt";
const DAY: f64 = 24.0 * 3600.0;
/// "Remind me later" is three days.
const LATER: f64 = 3.0 * DAY;
const RETRY: f64 = 3600.0;
/// The package is about 20 MB: anything much bigger isn't it.
const MAX_PACKAGE: u64 = 300 << 20;
const MAX_ANSWER: u64 = 4 << 20;
const MAX_NOTES: usize = 64 * 1024;
/// The programs in a package. The first one is the app.
const PROGRAMS: [&str; 2] = if cfg!(windows) { ["sheetforge.exe", "sheetforge-mcp.exe"] } else { ["sheetforge", "sheetforge-mcp"] };

/// The package for this kind of computer, if there is one.
const PACKAGE: Option<&str> = if cfg!(all(windows, target_arch = "x86_64")) {
    Some("sheetforge-windows-x64.zip")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("sheetforge-linux-x86_64.zip")
} else {
    None
};

// ------------------------------------------------------------------ releases

/// `0.3.0` or `v0.3.0`. Anything else (`0.3.0-test`) isn't a release to offer.
fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim().trim_start_matches('v').split('.').map(|p| if p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None });
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn newer(latest: &str, current: &str) -> bool {
    matches!((numbers(latest), numbers(current)), (Some(a), Some(b)) if a > b)
}

#[derive(Clone, Debug, PartialEq)]
struct Package {
    name: String,
    url: String,
    size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    version: String,
    notes: String,
    page: String,
    package: Option<Package>,
    sums: Option<String>,
}

impl Release {
    /// GitHub's answer about the newest release. Links that lead anywhere but this project's own
    /// releases (`from`) are left out.
    fn parse(json: &[u8], from: &str) -> Result<Release, String> {
        let v: serde_json::Value = serde_json::from_slice(json).map_err(|_| "GitHub's answer couldn't be read".to_string())?;
        let text = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string();
        let flag = |k: &str| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false);
        let tag = text(&v, "tag_name");
        if flag("draft") || flag("prerelease") || numbers(&tag).is_none() {
            return Err("GitHub's newest release isn't a finished version".into());
        }
        let mut notes = text(&v, "body");
        if notes.len() > MAX_NOTES {
            notes.truncate(notes.floor_char_boundary(MAX_NOTES));
        }
        let files: Vec<Package> = v
            .get("assets")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .map(|a| Package { name: text(a, "name"), url: text(a, "browser_download_url"), size: a.get("size").and_then(|s| s.as_u64()).unwrap_or(0) })
            .filter(|p| p.url.starts_with(from))
            .collect();
        let find = |name: &str| files.iter().find(|p| p.name == name).cloned();
        Ok(Release {
            version: tag.trim().trim_start_matches('v').to_string(),
            notes,
            page: Some(text(&v, "html_url")).filter(|u| u.starts_with(from)).unwrap_or_else(|| PAGE.into()),
            package: PACKAGE.and_then(find),
            sums: find(SUMS).map(|p| p.url),
        })
    }
}

/// What's kept between runs (with the settings).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memo {
    /// "Check for updates automatically" is turned off.
    pub off: bool,
    /// "Skip this version".
    skipped: String,
    /// "Remind me later": no button before this (seconds since 1970).
    remind_after: f64,
}

impl Memo {
    fn offers(&self, r: &Release, current: &str, now: f64) -> bool {
        // (A clock that was wrong when "later" was clicked can't hide updates for years.)
        newer(&r.version, current) && self.skipped != r.version && !(now < self.remind_after && self.remind_after - now <= LATER)
    }
}

fn now() -> f64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

// ------------------------------------------------------------------ what's going on

#[derive(Clone, Debug, Default, PartialEq)]
enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Failed(String),
}

/// How far a download is, shared with the thread that does it.
#[derive(Default)]
struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
}

impl Progress {
    fn go_on(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) { Err("cancelled".into()) } else { Ok(()) }
    }
}

type Check = Receiver<Result<Option<Release>, String>>;

#[derive(Default)]
pub struct Updater {
    pub memo: Memo,
    open: bool,
    status: Status,
    release: Option<Release>,
    /// The check under way, and whether the user asked for it.
    check: Option<(Check, bool)>,
    /// When to check by itself again (0: hasn't since the start).
    next_check: f64,
    job: Option<(Receiver<Result<(), String>>, Arc<Progress>)>,
    /// How the last "Update now" ended.
    installed: Option<Result<(), String>>,
    /// Whether this copy can be replaced where it is (found out when the window opens).
    can_replace: Option<bool>,
}

/// Where this copy was started from. Asked once, at the start: afterwards Linux says
/// "sheetforge (deleted)" when the file has been replaced.
pub fn this_program() -> Option<&'static Path> {
    static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}

/// Run straight from cargo's folder: a copy somebody is working on.
fn just_compiled(exe: &Path) -> bool {
    let names: Vec<_> = exe.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    names.iter().any(|n| n == "target") && names.iter().rev().skip(1).take(2).any(|n| n == "release" || n == "debug")
}

fn checks_by_itself(memo: &Memo) -> bool {
    !crate::files::WEB && !memo.off && std::env::var("SHEETFORGE_UPDATE_CHECK").as_deref() != Ok("0") && this_program().is_some_and(|e| !just_compiled(e))
}

/// Where to ask, and what the links in the answer have to start with. Test builds can be pointed
/// at a server on this computer.
fn feed() -> (String, String) {
    if cfg!(debug_assertions)
        && let Ok(url) = std::env::var("SHEETFORGE_UPDATE_FEED")
        && url.starts_with("http://127.0.0.1:")
    {
        let base = url.rsplit_once('/').map_or(url.clone(), |(b, _)| format!("{b}/"));
        return (url, base);
    }
    (LATEST.into(), RELEASES.into())
}

/// Every frame: start a check when one is due and collect what has finished.
pub fn tick(app: &mut App, ctx: &egui::Context) {
    if crate::files::WEB {
        return;
    }
    let t = now();
    if app.update.next_check == 0.0 {
        app.update.next_check = t;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(exe) = this_program() {
            install::clean_up(exe);
        }
    }
    collect(app, t);
    if app.update.check.is_none() && app.update.job.is_none() && checks_by_itself(&app.update.memo) {
        // (A clock set back doesn't stop the checks.)
        if t >= app.update.next_check || app.update.next_check - t > DAY {
            start_check(app, ctx, false);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((app.update.next_check - t).clamp(1.0, DAY)));
        }
    }
}

fn collect(app: &mut App, t: f64) {
    let u = &mut app.update;
    if let Some((rx, asked)) = &u.check {
        let asked = *asked;
        let answer = match rx.try_recv() {
            Ok(a) => Some(a),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the check stopped".into())),
        };
        if let Some(a) = answer {
            u.check = None;
            u.next_check = t + if a.is_ok() { DAY } else { RETRY };
            match a {
                Ok(r) => {
                    let found = r.filter(|r| newer(&r.version, VERSION));
                    u.status = if found.is_some() { Status::Idle } else { Status::UpToDate };
                    if found.is_some() && asked {
                        (u.memo.skipped, u.memo.remind_after) = (String::new(), 0.0);
                    }
                    if !matches!(u.installed, Some(Ok(()))) {
                        u.release = found;
                    }
                }
                Err(e) => u.status = if asked { Status::Failed(e) } else { Status::Idle },
            }
        }
    }
    if let Some((rx, _)) = &u.job {
        let end = match rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("the update stopped".into())),
        };
        if let Some(end) = end {
            u.job = None;
            u.installed = Some(end);
            u.open = true;
        }
    }
}

fn start_check(app: &mut App, ctx: &egui::Context, asked: bool) {
    let (tx, rx) = std::sync::mpsc::channel();
    app.update.check = Some((rx, asked));
    if asked {
        app.update.status = Status::Checking;
    }
    let ctx = ctx.clone();
    crate::files::spawn(move || {
        let _ = tx.send(newest());
        ctx.request_repaint();
    });
}

/// The newest release (None: there isn't any yet).
fn newest() -> Result<Option<Release>, String> {
    #[cfg(target_arch = "wasm32")]
    return Ok(None);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (url, from) = feed();
        net::get(&url, MAX_ANSWER)?.map(|b| Release::parse(&b, &from)).transpose()
    }
}

/// Help ▸ Check for updates.
pub fn check_now(app: &mut App, ctx: &egui::Context) {
    app.update.open = true;
    if app.update.job.is_some() || matches!(app.update.installed, Some(Ok(()))) {
        return;
    }
    if let Some((_, asked)) = &mut app.update.check {
        *asked = true;
        app.update.status = Status::Checking;
        return;
    }
    start_check(app, ctx, true);
}

fn start_install(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (Some(r), Some(exe)) = (app.update.release.clone(), this_program()) else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = Arc::new(Progress::default());
        app.update.installed = None;
        app.update.job = Some((rx, progress.clone()));
        let ctx = ctx.clone();
        crate::files::spawn(move || {
            let _ = tx.send(install::run(&r, exe, &progress));
            ctx.request_repaint();
        });
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

// ------------------------------------------------------------------ restarting

/// What to start once this copy has closed: the program and its arguments.
static RESTART: Mutex<Option<(PathBuf, Vec<std::ffi::OsString>)>> = Mutex::new(None);

/// Close (asking about unsaved work first) and come back as the new version, with the same
/// project open.
fn restart(app: &mut App) {
    let Some(exe) = this_program() else { return };
    app.guard(Pending::Restart(exe.to_path_buf()));
}

/// The arguments for the new copy: this one's own switches, then the project.
fn restart_args(own: impl Iterator<Item = std::ffi::OsString>, project: Option<&Path>) -> Vec<std::ffi::OsString> {
    let mut out = vec!["--after-update".into()];
    let mut own = own.peekable();
    while let Some(a) = own.next() {
        if a == "--no-control" {
            out.push(a);
        } else if a == "--control" {
            out.push(a);
            out.extend(own.next());
        } else if a == "--" {
            break;
        }
    }
    if let Some(p) = project {
        out.push("--".into());
        out.push(p.into());
    }
    out
}

/// The window is about to close for the restart.
pub fn restart_after_closing(exe: PathBuf, project: Option<&Path>) {
    if let Ok(mut r) = RESTART.lock() {
        *r = Some((exe, restart_args(std::env::args_os().skip(1), project)));
    }
}

/// The window has closed: start the new version if that's what it closed for.
#[cfg(not(target_arch = "wasm32"))]
pub fn start_new_version() {
    use std::process::{Command, Stdio};
    let Some((exe, args)) = RESTART.lock().ok().and_then(|mut r| r.take()) else { return };
    if let Err(e) = Command::new(&exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
        eprintln!("can't start {}: {e}", exe.display());
    }
}

/// Started by the copy this one replaced: give it a moment to let go of the control port and its
/// files.
#[cfg(not(target_arch = "wasm32"))]
pub fn wait_for_old_copy(port: Option<u16>) {
    for _ in 0..50 {
        if port.is_none_or(|p| std::net::TcpListener::bind(("127.0.0.1", p)).is_ok()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

// ------------------------------------------------------------------ on screen

/// The button at the top right: there only when there's something to update to.
pub fn button(app: &mut App, ui: &mut egui::Ui) {
    let ready = matches!(app.update.installed, Some(Ok(())));
    let Some(r) = app.update.release.as_ref() else { return };
    if !ready && app.update.job.is_none() && !app.update.memo.offers(r, VERSION, now()) {
        return;
    }
    let long = if ready { "Restart to update".to_string() } else { format!("Update to {}", r.version) };
    let tip = if ready { format!("SheetForge {} is ready: restart to use it", r.version) } else { format!("SheetForge {} is available: see what's new", r.version) };
    let font = egui::FontId::proportional(12.5);
    let ink = egui::Color32::WHITE;
    let mut g = ui.painter().layout_no_wrap(long, font.clone(), ink);
    if g.size().x + 44.0 > ui.available_width() {
        g = ui.painter().layout_no_wrap("Update".into(), font, ink);
    }
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(g.size().x + 32.0, 22.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, g.text()));
    let p = ui.painter();
    p.rect_filled(rect, 11.0, if resp.hovered() || resp.has_focus() { theme::ACCENT } else { theme::PRIMARY });
    // An arrow into a tray: get the new one.
    let (c, s) = (egui::pos2(rect.left() + 14.0, rect.center().y), egui::Stroke::new(1.6, ink));
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    p.line_segment([at(0.0, -5.0), at(0.0, 1.8)], s);
    p.add(egui::Shape::line(vec![at(-3.0, -1.0), at(0.0, 2.0), at(3.0, -1.0)], s));
    p.line_segment([at(-4.5, 5.0), at(4.5, 5.0)], s);
    p.galley(egui::pos2(rect.left() + 23.0, rect.center().y - g.size().y / 2.0), g, ink);
    if resp.on_hover_text(tip).clicked() {
        app.update.open = !app.update.open;
    }
}

/// The two lines in the Help menu.
pub fn menu(app: &mut App, ui: &mut egui::Ui) {
    if crate::files::WEB {
        return;
    }
    if ui.button("Check for updates").clicked() {
        let ctx = ui.ctx().clone();
        check_now(app, &ctx);
    }
    let mut on = !app.update.memo.off;
    if ui.checkbox(&mut on, "Check for updates automatically").on_hover_text("At every start and once a day, SheetForge asks GitHub for the newest version. It sends nothing about you or your drawings.").changed() {
        app.update.memo.off = !on;
    }
}

enum Act {
    Install,
    Browser(String),
    Skip,
    Later,
    Cancel,
    Restart,
    Close,
}

/// The Update window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.update.open {
        app.update.can_replace = None;
        return;
    }
    let can_replace = *app.update.can_replace.get_or_insert_with(|| {
        #[cfg(not(target_arch = "wasm32"))]
        return this_program().is_some_and(install::can_replace);
        #[cfg(target_arch = "wasm32")]
        false
    });
    let u = &app.update;
    let mut act: Option<Act> = None;
    let mut open = true;
    let offer = u.release.as_ref().filter(|_| !matches!(u.status, Status::Checking | Status::Failed(_)));
    let title = match offer {
        Some(_) if matches!(u.installed, Some(Ok(()))) => "Update installed",
        Some(_) => "Update available",
        None => "Check for updates",
    };
    egui::Window::new(title).id(egui::Id::unique("update_window")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(440.0_f32.min(ctx.content_rect().width() - 40.0));
        let have = RichText::new(format!("You have {VERSION}.")).color(theme::TEXT_DIM);
        let Some(r) = offer else {
            match &u.status {
                Status::Failed(e) => ui.label(RichText::new(format!("Couldn't check: {e}.")).color(theme::WARN)),
                Status::UpToDate => ui.label(RichText::new("SheetForge is up to date.").size(15.0).strong()),
                _ => ui.label("Checking…"),
            };
            ui.label(have);
            ui.add_space(6.0);
            if ui.button("Close").clicked() {
                act = Some(Act::Close);
            }
            return;
        };
        let done = matches!(u.installed, Some(Ok(())));
        ui.label(RichText::new(if done { format!("SheetForge {} is installed", r.version) } else { format!("SheetForge {} is available", r.version) }).size(17.0).strong());
        if done {
            ui.label("Restart to use it. You'll be asked first if your drawing isn't saved.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if main_button(ui, "Restart now") {
                    act = Some(Act::Restart);
                }
                if ui.button("Later").clicked() {
                    act = Some(Act::Close);
                }
            });
            return;
        }
        ui.label(have);
        ui.add_space(4.0);
        egui::Frame::new().fill(theme::PANEL_LO).corner_radius(5.0).inner_margin(10).show(ui, |ui| {
            egui::ScrollArea::vertical().max_height(260.0_f32.min(ctx.content_rect().height() * 0.4)).auto_shrink([false, true]).show(ui, |ui| notes(ui, &r.notes));
        });
        ui.add_space(4.0);
        if let Some((_, p)) = &u.job {
            let (d, t) = (p.done.load(Ordering::Relaxed) as f32, p.total.load(Ordering::Relaxed).max(1) as f32);
            const MB: f32 = 1048576.0;
            ui.add(egui::ProgressBar::new((d / t).min(1.0)).text(if d < t { format!("Downloading {:.1} of {:.1} MB", d / MB, t / MB) } else { "Checking and installing…".into() }));
            ui.add_space(4.0);
            if ui.button("Cancel").clicked() {
                act = Some(Act::Cancel);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }
        let one_click = can_replace && r.package.is_some() && r.sums.is_some();
        if let Some(Err(e)) = &u.installed {
            ui.label(RichText::new(format!("The update didn't install: {e}. This copy wasn't changed.")).color(theme::WARN));
        } else if !one_click {
            ui.label(RichText::new("SheetForge can't replace this copy by itself, so download the new one and put it in its place.").color(theme::TEXT_DIM));
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if one_click && main_button(ui, if u.installed.is_some() { "Try again" } else { "Update now" }) {
                act = Some(Act::Install);
            }
            if !(one_click && u.installed.is_none()) && ui.button("Download in browser").clicked() {
                act = Some(Act::Browser(r.package.as_ref().map_or(r.page.clone(), |p| p.url.clone())));
            }
            if ui.button("Remind me later").on_hover_text("Hides the button for three days").clicked() {
                act = Some(Act::Later);
            }
            if ui.button("Skip this version").on_hover_text("Hides the button until there's a newer one").clicked() {
                act = Some(Act::Skip);
            }
            if ui.button("Release page").clicked() {
                act = Some(Act::Browser(r.page.clone()));
            }
        });
    });
    let version = app.update.release.as_ref().map(|r| r.version.clone()).unwrap_or_default();
    let u = &mut app.update;
    match act {
        Some(Act::Install) => start_install(app, ctx),
        Some(Act::Browser(url)) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        Some(Act::Skip) => {
            u.memo.skipped = version;
            u.open = false;
        }
        Some(Act::Later) => {
            u.memo.remind_after = now() + LATER;
            u.open = false;
        }
        Some(Act::Cancel) => {
            // The thread sees the flag at its next step and cleans up after itself.
            if let Some((_, p)) = u.job.take() {
                p.cancel.store(true, Ordering::Relaxed);
            }
        }
        Some(Act::Restart) => {
            u.open = false;
            restart(app);
        }
        Some(Act::Close) => u.open = false,
        None => u.open &= open,
    }
    if !app.update.open && matches!(app.update.status, Status::Failed(_) | Status::UpToDate) {
        app.update.status = Status::Idle;
    }
}

fn main_button(ui: &mut egui::Ui, text: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(text).strong().color(egui::Color32::WHITE)).fill(theme::PRIMARY)).clicked()
}

/// Release notes, close enough: headings, bullets and plain lines.
fn notes(ui: &mut egui::Ui, text: &str) {
    if text.trim().is_empty() {
        ui.label(RichText::new("This release has no notes.").color(theme::TEXT_DIM));
    }
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() {
            ui.add_space(3.0);
        } else if l.starts_with('#') {
            ui.label(RichText::new(plain(l.trim_start_matches('#').trim())).size(14.5).strong());
        } else if let Some(item) = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")) {
            ui.horizontal_top(|ui| {
                ui.add_space(if line.starts_with(' ') { 18.0 } else { 4.0 });
                ui.label("•");
                ui.add(egui::Label::new(plain(item)).wrap());
            });
        } else {
            ui.label(plain(l));
        }
    }
}

/// Without Markdown's stars and backticks; a link becomes its text.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(a) = rest.find('[') {
        let link = rest[a..].find("](").map(|m| a + m).and_then(|m| rest[m..].find(')').map(|e| (m, m + e)));
        let Some((m, e)) = link else { break };
        out.push_str(&rest[..a]);
        out.push_str(&rest[a + 1..m]);
        rest = &rest[e + 1..];
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

// ------------------------------------------------------------------ the network

#[cfg(not(target_arch = "wasm32"))]
mod net {
    use super::*;
    use std::io::{Read, Write};
    use std::time::Duration;

    /// One GET: the answer, or None for "there's nothing there" (404).
    fn call(url: &str, limit: Duration) -> Result<Option<ureq::http::Response<ureq::Body>>, String> {
        // (Marked old for having no post-quantum ciphers. The one that has them needs a C toolchain
        // for every system SheetForge is built for, and nothing secret is sent here.)
        #[allow(deprecated)]
        let ring = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).unversioned_rustls_crypto_provider(Arc::new(ring)).build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(tls)
            // (Test builds may ask a server on this computer.)
            .https_only(!(cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:")))
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(limit))
            .max_redirects(4)
            // GitHub wants a name; this one says nothing about the computer or the version.
            .user_agent("SheetForge-update-check")
            .build()
            .into();
        let r = agent.get(url).call().map_err(|e| match e {
            ureq::Error::HostNotFound => "GitHub can't be reached (is this computer online?)".to_string(),
            e => e.to_string(),
        })?;
        match r.status().as_u16() {
            200 => Ok(Some(r)),
            404 => Ok(None),
            403 | 429 => Err("GitHub is busy, try again in an hour".into()),
            s => Err(format!("GitHub answered with error {s}")),
        }
    }

    pub fn get(url: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
        let Some(mut r) = call(url, Duration::from_secs(20))? else { return Ok(None) };
        r.body_mut().with_config().limit(max).read_to_vec().map(Some).map_err(|e| e.to_string())
    }

    pub fn download(url: &str, to: &Path, p: &Progress) -> Result<(), String> {
        let mut r = call(url, Duration::from_secs(30 * 60))?.ok_or("the download isn't there")?;
        let mut body = r.body_mut().with_config().limit(MAX_PACKAGE).reader();
        let mut f = std::fs::File::create(to).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 1 << 16];
        loop {
            p.go_on()?;
            let n = body.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            p.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        f.sync_all().map_err(|e| e.to_string())
    }
}

// ------------------------------------------------------------------ putting it in place

/// Nothing is replaced until the download matches the release's checksum and the new program has
/// started once and said its version. If replacing fails half way, the old programs go back.
#[cfg(not(target_arch = "wasm32"))]
mod install {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// This copy can be swapped for a new one: a normal install, in a folder we can write to.
    pub fn can_replace(exe: &Path) -> bool {
        let Some(dir) = exe.parent() else { return false };
        if PACKAGE.is_none() || just_compiled(exe) {
            return false;
        }
        let probe = dir.join(format!(".sheetforge-probe-{}", std::process::id()));
        let ok = std::fs::File::create_new(&probe).is_ok();
        if ok {
            let _ = std::fs::remove_file(&probe);
        }
        ok
    }

    /// `<sha-256>  <file>` lines: the one for `name`.
    pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
        sums.lines().find_map(|l| {
            let (hash, file) = l.trim().split_once(char::is_whitespace)?;
            (file.trim_start().trim_start_matches('*') == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
        })
    }

    pub fn checksum(path: &Path) -> Result<String, String> {
        let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut h = Sha256::new();
        std::io::copy(&mut f, &mut h).map_err(|e| e.to_string())?;
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }

    pub fn run(r: &Release, exe: &Path, p: &Progress) -> Result<(), String> {
        let pkg = r.package.as_ref().ok_or("this release has no package for this computer")?;
        let sums = r.sums.as_ref().ok_or("this release has no checksums")?;
        let dir = exe.parent().ok_or("this copy has no folder")?;
        if pkg.size > MAX_PACKAGE {
            return Err("the package is far too big".into());
        }
        p.total.store(pkg.size, Ordering::Relaxed);
        let sums = net::get(sums, MAX_ANSWER)?.ok_or("the checksums aren't there")?;
        let want = checksum_for(&String::from_utf8_lossy(&sums), &pkg.name).ok_or("the package isn't in the release's checksums")?;
        // Beside the program, so putting the new one in place is only a rename.
        let work = dir.join(format!(".sheetforge-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir(&work).map_err(|e| format!("can't write to {}: {e}", dir.display()))?;
        let result = (|| {
            let zip = work.join(&pkg.name);
            net::download(&pkg.url, &zip, p)?;
            if checksum(&zip)? != want {
                return Err("the download doesn't match the release's checksum".to_string());
            }
            let new = unpack(&zip, &work)?;
            try_out(&new[0], &r.version)?;
            p.go_on()?;
            put_in_place(&new, exe)
        })();
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    /// Take the programs (and nothing else) out of the package.
    pub fn unpack(zip: &Path, to: &Path) -> Result<Vec<PathBuf>, String> {
        let bad = |e: zip::result::ZipError| format!("the package can't be read: {e}");
        let mut z = zip::ZipArchive::new(std::fs::File::open(zip).map_err(|e| e.to_string())?).map_err(bad)?;
        let mut out = vec![];
        for program in PROGRAMS {
            let i = (0..z.len())
                .find(|&i| z.by_index(i).is_ok_and(|f| f.is_file() && f.name().is_ok_and(|n| n.rsplit(['/', '\\']).next() == Some(program))))
                .ok_or_else(|| format!("the package has no {program}"))?;
            let path = to.join(program);
            let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            let mut from = std::io::Read::take(z.by_index(i).map_err(bad)?, MAX_PACKAGE);
            std::io::copy(&mut from, &mut f).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
            }
            out.push(path);
        }
        Ok(out)
    }

    /// Start the new program once to see that it runs on this computer.
    pub fn try_out(program: &Path, version: &str) -> Result<(), String> {
        let no = |why: String| format!("the new version doesn't run on this computer ({why})");
        let mut tries = 0;
        let mut child = loop {
            match Command::new(program).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
                Ok(c) => break c,
                // Another thread was starting a program just as this file was written.
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(no(e.to_string())),
            }
        };
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() < Duration::from_secs(30) => std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(no("it doesn't answer".into()));
                }
            }
        };
        let mut said = String::new();
        if let Some(mut out) = child.stdout.take() {
            let _ = std::io::Read::read_to_string(&mut std::io::Read::take(&mut out, 4096), &mut said);
        }
        if !status.success() {
            return Err(no(status.to_string()));
        }
        if said.split_whitespace().last() != Some(version) {
            return Err(no("it isn't the version it should be".into()));
        }
        Ok(())
    }

    /// Where the old copy of `target` can go for now.
    fn old_names(target: &Path) -> impl Iterator<Item = PathBuf> + '_ {
        (0..10).map(move |i| {
            let mut n = target.as_os_str().to_owned();
            n.push(if i == 0 { ".old".to_string() } else { format!(".old{i}") });
            PathBuf::from(n)
        })
    }

    /// Swap the new programs in. A running program can't be overwritten on Windows but it can be
    /// renamed, so the old ones step aside and are deleted when nothing runs them any more.
    pub fn put_in_place(new: &[PathBuf], exe: &Path) -> Result<(), String> {
        let dir = exe.parent().ok_or("this copy has no folder")?;
        // The app goes under whatever name it has here; the AI helper only where it already is.
        let mcp = dir.join(PROGRAMS[1]);
        let mut jobs = vec![];
        if mcp.is_file() && mcp != exe {
            jobs.push((&new[1], mcp));
        }
        jobs.push((&new[0], exe.to_path_buf()));
        let mut done: Vec<(PathBuf, PathBuf)> = vec![];
        for (from, target) in jobs {
            let step = (|| {
                let old = old_names(&target).find(|o| !o.exists() || std::fs::remove_file(o).is_ok()).ok_or("old copies are still in use")?;
                std::fs::rename(&target, &old).map_err(|e| format!("{}: {e}", target.display()))?;
                if let Err(e) = std::fs::rename(from, &target) {
                    let _ = std::fs::rename(&old, &target);
                    return Err(format!("{}: {e}", target.display()));
                }
                Ok(old)
            })();
            match step {
                Ok(old) => done.push((old, target)),
                Err(e) => {
                    for (old, target) in done.into_iter().rev() {
                        // (Windows doesn't rename over a file that's there.)
                        let _ = std::fs::remove_file(&target);
                        let _ = std::fs::rename(old, target);
                    }
                    return Err(e);
                }
            }
        }
        // Linux lets go of them at once; Windows at the next start.
        for (old, _) in done {
            let _ = std::fs::remove_file(old);
        }
        Ok(())
    }

    /// Delete the copies the last update moved aside.
    pub fn clean_up(exe: &Path) {
        let Some(dir) = exe.parent() else { return };
        for target in [exe.to_path_buf(), dir.join(PROGRAMS[1])] {
            // Only next to a program that's there: an old copy on its own is somebody's.
            if target.is_file() {
                for old in old_names(&target).filter(|o| o.is_file()) {
                    let _ = std::fs::remove_file(old);
                }
            }
        }
        // Work folders of updates that were cut off (not of one going on in another window).
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let old = e.metadata().is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs_f64() > DAY)));
            if old && e.file_name().to_string_lossy().starts_with(".sheetforge-update-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str) -> Vec<u8> {
        let file = |n: &str, url: &str| serde_json::json!({"name": n, "size": 5, "browser_download_url": url});
        serde_json::to_vec(&serde_json::json!({
            "tag_name": tag, "draft": false, "prerelease": false, "body": "## New\n- **One** thing",
            "html_url": format!("{RELEASES}tag/{tag}"),
            "assets": [
                file("sheetforge-windows-x64.zip", &format!("{RELEASES}download/{tag}/sheetforge-windows-x64.zip")),
                file("sheetforge-linux-x86_64.zip", &format!("{RELEASES}download/{tag}/sheetforge-linux-x86_64.zip")),
                file(SUMS, &format!("{RELEASES}download/{tag}/{SUMS}")),
            ],
        }))
        .unwrap()
    }

    #[test]
    fn only_newer_finished_versions_are_offered() {
        for (a, b, want) in [("0.3.0", "0.2.0", true), ("v0.10.0", "0.9.9", true), ("1.0.0", "0.99.0", true), ("0.2.0", "0.2.0", false), ("0.1.9", "0.2.0", false), ("0.3.0-rc1", "0.2.0", false), ("0.3", "0.2.0", false), ("0.3.0.1", "0.2.0", false), ("", "0.2.0", false), ("+1.0.0", "0.2.0", false)] {
            assert_eq!(newer(a, b), want, "{a} after {b}");
        }
        assert!(numbers(VERSION).is_some(), "this version can be compared");
        let r = Release::parse(&answer("v0.3.0"), RELEASES).unwrap();
        assert_eq!(r.version, "0.3.0");
        assert!(r.sums.is_some());
        assert_eq!(r.package.is_some(), PACKAGE.is_some());
        let mut memo = Memo::default();
        assert!(memo.offers(&r, "0.2.0", 1e9) && !memo.offers(&r, "0.3.0", 1e9));
        memo.remind_after = 1e9 + LATER;
        assert!(!memo.offers(&r, "0.2.0", 1e9 + 60.0) && memo.offers(&r, "0.2.0", 1e9 + LATER + 1.0));
        assert!(memo.offers(&r, "0.2.0", 1e6), "a clock that was years ahead doesn't hide it");
        memo = Memo { skipped: "0.3.0".into(), ..Default::default() };
        assert!(!memo.offers(&r, "0.2.0", 1e9));
        assert!(memo.offers(&Release::parse(&answer("v0.3.1"), RELEASES).unwrap(), "0.2.0", 1e9), "the one after a skipped one");
    }

    #[test]
    fn answers_that_are_wrong_are_refused() {
        assert!(Release::parse(b"<html>", RELEASES).is_err());
        assert!(Release::parse(b"{}", RELEASES).is_err());
        assert!(Release::parse(&answer("nightly"), RELEASES).is_err());
        let mut v: serde_json::Value = serde_json::from_slice(&answer("v0.3.0")).unwrap();
        v["prerelease"] = true.into();
        assert!(Release::parse(&serde_json::to_vec(&v).unwrap(), RELEASES).is_err());
        // Files and pages that are somewhere else.
        v["prerelease"] = false.into();
        v["html_url"] = "https://example.com/".into();
        for a in v["assets"].as_array_mut().unwrap() {
            a["browser_download_url"] = "https://github.com/TTTray/sheetforge-evil/releases/x.zip".into();
        }
        let r = Release::parse(&serde_json::to_vec(&v).unwrap(), RELEASES).unwrap();
        assert_eq!((r.package, r.sums, r.page.as_str()), (None, None, PAGE));
        // Long notes are cut between letters.
        v["body"] = "é".repeat(MAX_NOTES).into();
        assert!(Release::parse(&serde_json::to_vec(&v).unwrap(), RELEASES).unwrap().notes.len() <= MAX_NOTES);
    }

    #[test]
    fn notes_read_plainly() {
        assert_eq!(plain("**Bold** and `code`, see [the guide](https://x.y/z) or [that](b)."), "Bold and code, see the guide or that.");
        for s in ["[", "[a]", "[a](", "](", "a ] b [ c"] {
            assert_eq!(plain(s), s);
        }
    }

    #[test]
    fn copies_being_worked_on_are_left_alone() {
        for (p, want) in [("/x/target/release/sheetforge", true), ("/x/target/debug/sheetforge", true), ("/x/target/debug/deps/sheetforge-1", true), ("/home/a/.local/bin/sheetforge", false), ("/games/target/sheetforge", false), ("/opt/release/sheetforge", false)] {
            assert_eq!(just_compiled(Path::new(p)), want, "{p}");
        }
    }

    #[test]
    fn a_restart_keeps_the_switches_and_the_project() {
        let args = |a: &[&str], p: Option<&str>| restart_args(a.iter().map(|s| s.into()), p.map(Path::new)).iter().map(|s| s.to_string_lossy().to_string()).collect::<Vec<_>>();
        assert_eq!(args(&[], None), ["--after-update"]);
        assert_eq!(args(&["old.sfg", "--control", "27990"], Some("/a b/new.sfg")), ["--after-update", "--control", "27990", "--", "/a b/new.sfg"]);
        assert_eq!(args(&["--after-update", "--no-control", "--", "--control"], None), ["--after-update", "--no-control"]);
    }

    #[cfg(unix)]
    mod installing {
        use super::*;
        use std::io::Write;

        struct Dir(PathBuf);
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        fn dir(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("sf-update-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("work")).unwrap();
            Dir(d)
        }
        fn package(at: &Path, files: &[(&str, &str)]) {
            let mut z = zip::ZipWriter::new(std::fs::File::create(at).unwrap());
            for (n, text) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(text.as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        const NEW: &str = "#!/bin/sh\necho SheetForge 9.9.9\n";

        #[test]
        fn a_package_goes_in_place_of_the_old_programs() {
            let d = dir("swap");
            let (exe, mcp, zip) = (d.0.join("my-sheetforge"), d.0.join("sheetforge-mcp"), d.0.join("p.zip"));
            std::fs::write(&exe, "old app").unwrap();
            std::fs::write(&mcp, "old mcp").unwrap();
            package(&zip, &[("SheetForge/README.txt", "hi"), ("SheetForge/sheetforge-mcp", "new mcp"), ("SheetForge/sheetforge", NEW)]);
            let new = install::unpack(&zip, &d.0.join("work")).unwrap();
            install::try_out(&new[0], "9.9.9").unwrap();
            assert!(install::try_out(&new[0], "9.9.8").unwrap_err().contains("isn't the version"));
            install::put_in_place(&new, &exe).unwrap();
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), NEW);
            assert_eq!(std::fs::read_to_string(&mcp).unwrap(), "new mcp");
            let mut left: Vec<_> = std::fs::read_dir(&d.0).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
            left.sort();
            assert_eq!(left, ["my-sheetforge", "p.zip", "sheetforge-mcp", "work"], "nothing else is left behind");
        }

        #[test]
        fn without_the_ai_helper_only_the_app_is_replaced() {
            let d = dir("alone");
            let (exe, zip) = (d.0.join("sheetforge"), d.0.join("p.zip"));
            std::fs::write(&exe, "old app").unwrap();
            package(&zip, &[("sheetforge-mcp", "new mcp"), ("sheetforge", NEW)]);
            install::put_in_place(&install::unpack(&zip, &d.0.join("work")).unwrap(), &exe).unwrap();
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), NEW);
            assert!(!d.0.join("sheetforge-mcp").exists());
        }

        #[test]
        fn when_something_fails_the_old_programs_stay() {
            let d = dir("fail");
            let (exe, mcp, zip) = (d.0.join("sheetforge"), d.0.join("sheetforge-mcp"), d.0.join("p.zip"));
            std::fs::write(&exe, "old app").unwrap();
            std::fs::write(&mcp, "old mcp").unwrap();
            // The app itself goes missing after the helper was already replaced.
            package(&zip, &[("sheetforge", NEW), ("sheetforge-mcp", "new mcp")]);
            let new = install::unpack(&zip, &d.0.join("work")).unwrap();
            std::fs::remove_file(&new[0]).unwrap();
            assert!(install::put_in_place(&new, &exe).is_err());
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old app");
            assert_eq!(std::fs::read_to_string(&mcp).unwrap(), "old mcp");
            // A package without the app, one that isn't a package, and a program that won't run.
            package(&zip, &[("readme.txt", "hi")]);
            assert!(install::unpack(&zip, &d.0.join("work")).unwrap_err().contains("has no sheetforge"));
            std::fs::write(&zip, "not a zip").unwrap();
            assert!(install::unpack(&zip, &d.0.join("work")).is_err());
            std::fs::write(&exe, "#!/bin/sh\nexit 3\n").unwrap();
            assert!(install::try_out(&exe, "9.9.9").is_err());
        }

        #[test]
        fn checksums_are_read_and_worked_out() {
            let d = dir("sums");
            let f = d.0.join("a.zip");
            std::fs::write(&f, "abc").unwrap();
            let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
            assert_eq!(install::checksum(&f).unwrap(), h);
            let sums = format!("{}  b.zip\n{}  a.zip\n", "0".repeat(64), h.to_uppercase());
            assert_eq!(install::checksum_for(&sums, "a.zip").as_deref(), Some(h));
            assert_eq!(install::checksum_for(&format!("{h} *a.zip"), "a.zip").as_deref(), Some(h));
            for bad in ["", "abc  a.zip", "a.zip"] {
                assert_eq!(install::checksum_for(bad, "a.zip"), None);
            }
            assert_eq!(install::checksum_for(&sums, "zip"), None);
        }
    }
}
