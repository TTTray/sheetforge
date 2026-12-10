//! SheetForge — free, open-source 2D CAD/CAM for CNC plasma tables.

mod app;
mod canvas;
mod control;
mod dialogs;
mod icons;
mod panels;
mod theme;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let mut control: Option<u16> = Some(control::DEFAULT_PORT);
    let mut open: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--control" => control = args.next().and_then(|p| p.parse().ok()),
            "--no-control" => control = None,
            "--help" | "-h" => {
                println!("sheetforge [file.sfg|file.dxf|file.svg|image] [--control PORT] [--no-control]");
                println!("  The control port (default {}) lets sheetforge-mcp drive the app.", control::DEFAULT_PORT);
                return Ok(());
            }
            other => open = Some(PathBuf::from(other)),
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SheetForge")
            .with_app_id("sheetforge")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([900.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("SheetForge", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, control, open)))))
}
