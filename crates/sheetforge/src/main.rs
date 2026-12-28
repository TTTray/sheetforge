//! SheetForge — free, open-source 2D CAD/CAM for CNC plasma tables.
// On Windows: no black console window beside the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autosave;
mod canvas;
mod control;
mod dialogs;
mod files;
mod gl3d;
mod icons;
mod makers_ui;
mod node_edit;
mod node_torchmate;
mod sc_ui;
mod sketch_screen;
mod panels;
mod sketch_tools;
mod sketch_ui;
mod table_model;
mod theme;
mod tuning_ui;
mod twin;
mod update;

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

/// The web build: SheetForge in a browser canvas (`web/index.html`).
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;
    wasm_bindgen_futures::spawn_local(async {
        let doc = web_sys::window().and_then(|w| w.document()).expect("no document");
        let canvas = doc.get_element_by_id("sheetforge").expect("no canvas #sheetforge").dyn_into::<web_sys::HtmlCanvasElement>().expect("#sheetforge is not a canvas");
        let started = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(app::App::new(cc, None, None)))))
            .await;
        // Swap the loading message for the app, or show what went wrong.
        if let Some(el) = doc.get_element_by_id("loading") {
            match started {
                Ok(_) => el.remove(),
                // As text, never as HTML.
                Err(e) => el.set_text_content(Some(&format!("SheetForge couldn't start: {e:?}"))),
            }
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    let _ = update::this_program();
    let mut control: Option<u16> = Some(control::DEFAULT_PORT);
    let mut open: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    let mut files_only = false;
    let mut after_update = false;
    while let Some(a) = args.next() {
        if files_only {
            open = Some(PathBuf::from(a));
            continue;
        }
        match a.as_str() {
            // Everything after `--` is a file, even if it looks like an option.
            "--" => files_only = true,
            "send" => {
                // `sheetforge send file.dxf`: hand files to the running app (or the inbox).
                let mut code = 0;
                show_in_console();
                for f in args.by_ref() {
                    if let Err(e) = send_file(&PathBuf::from(&f)) {
                        eprintln!("{f}: {e}");
                        code = 1;
                    }
                }
                std::process::exit(code);
            }
            "--control" => control = args.next().and_then(|p| p.parse().ok()),
            "--no-control" => control = None,
            // The copy that was just replaced started this one.
            "--after-update" => after_update = true,
            "--version" | "-V" => {
                show_in_console();
                println!("SheetForge {}", update::VERSION);
                return Ok(());
            }
            "--help" | "-h" => {
                show_in_console();
                println!("sheetforge [file.sfg|file.dxf|file.svg|image] [--control PORT] [--no-control]");
                println!("  The control port (default {}) lets sheetforge-mcp drive the app.", control::DEFAULT_PORT);
                return Ok(());
            }
            other => open = Some(PathBuf::from(other)),
        }
    }
    if after_update {
        update::wait_for_old_copy(control);
    }
    // Single instance: if SheetForge is already open, give it the file and get out of the way.
    if let Some(p) = &open
        && control == Some(control::DEFAULT_PORT)
        && forward_to_running(p).is_ok()
    {
        return Ok(());
    }
    let icon = image::load_from_memory(include_bytes!("../../../packaging/sheetforge-256.png")).ok().map(|i| {
        let i = i.to_rgba8();
        let (w, h) = i.dimensions();
        std::sync::Arc::new(egui::IconData { rgba: i.into_raw(), width: w, height: h })
    });
    let mut viewport = egui::ViewportBuilder::default();
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title("SheetForge")
            .with_app_id("sheetforge")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([900.0, 560.0])
            .with_drag_and_drop(true),
        // SHEETFORGE_CONFIG keeps everything (settings, autosave, libraries) in one folder —
        // used for portable installs and to keep test runs away from the real profile.
        persistence_path: std::env::var("SHEETFORGE_CONFIG").ok().map(|d| PathBuf::from(d).join("app.ron")),
        ..Default::default()
    };
    let end = eframe::run_native("SheetForge", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, control, open)))));
    update::start_new_version();
    end
}

/// A Windows program without its own console can still write to the one it was started from.
#[cfg(not(target_arch = "wasm32"))]
fn show_in_console() {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        // (Not when the output already goes to a file or another program.)
        if std::io::stdout().as_raw_handle().is_null() {
            // SAFETY: a plain system call; -1 means the program that started this one.
            unsafe { AttachConsole(u32::MAX) };
        }
    }
}

/// Ask a running SheetForge to open `path`. Err if none is listening.
#[cfg(not(target_arch = "wasm32"))]
fn forward_to_running(path: &std::path::Path) -> Result<(), String> {
    use std::io::{BufRead, BufReader, Write};
    let abs = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], control::DEFAULT_PORT));
    let mut s = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(60))).ok();
    let token = sheetforge_core::control_auth::read_token(&sheetforge_core::control_auth::default_config_dir()).ok_or("no control token")?;
    let msg = serde_json::json!({"id": 1, "method": "open_file", "params": {"path": abs, "ask": true}, "token": token});
    writeln!(s, "{msg}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    match v.get("error") {
        Some(e) => Err(e.to_string()),
        None => Ok(()),
    }
}

/// Send a file to SheetForge: straight into the running app, else into the inbox folder so it's
/// imported the next time SheetForge runs.
#[cfg(not(target_arch = "wasm32"))]
fn send_file(path: &std::path::Path) -> Result<(), String> {
    if forward_to_running(path).is_ok() {
        println!("sent {} to SheetForge", path.display());
        return Ok(());
    }
    let inbox = app::default_inbox();
    std::fs::create_dir_all(&inbox).map_err(|e| e.to_string())?;
    let name = path.file_name().ok_or("not a file")?;
    std::fs::copy(path, inbox.join(name)).map_err(|e| e.to_string())?;
    println!("SheetForge isn't running: queued {} in {}", path.display(), inbox.display());
    Ok(())
}
