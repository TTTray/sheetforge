//! "Send to SheetForge" for SolidCraft.
//!
//! Exports the flat pattern of a sheet-metal body, a sketch, or the top view of a plate as an
//! arcs-and-lines DXF (what plasma CAM wants) into the folder granted as `inbox`. SheetForge
//! watches that folder (~/SheetForge/Inbox by default) and imports whatever lands there.
//!
//! Plugins have no network access, so the hand-off is a file; SheetForge does the rest.

wit_bindgen::generate!({ path: "wit", world: "command-plugin" });

use craft::plugin::commands;
use craft::plugin::types::{FieldFailure, PluginError};
use exports::craft::plugin::entry::Guest;
use serde_json::{Value, json};

struct Plugin;

impl Guest for Plugin {
    fn execute(entry: String, params: String) -> Result<String, PluginError> {
        let p: Value = serde_json::from_str(&params).map_err(|e| invalid("params", e))?;
        match entry.as_str() {
            "flat-pattern" => flat_pattern(&p),
            "sketch" => sketch(&p),
            "top-view" => top_view(&p),
            _ => Err(invalid("entry", format!("no entry `{entry}`"))),
        }
    }
}

/// A safe file name inside the inbox: letters, digits, dash, underscore, dot.
fn file_name(p: &Value, fallback: &str) -> String {
    let raw = p["name"].as_str().unwrap_or("").trim();
    let raw = if raw.is_empty() { fallback } else { raw };
    let mut s: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    s = s.trim_matches(|c| c == '.' || c == '-').to_string();
    if s.is_empty() {
        s = fallback.to_string();
    }
    if s.len() > 80 {
        s.truncate(80);
    }
    if s.to_ascii_lowercase().ends_with(".dxf") { s } else { format!("{s}.dxf") }
}

fn str_or<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p[k].as_str().filter(|s| !s.trim().is_empty()).unwrap_or(d)
}

fn run(command: &str, args: Value) -> Result<Value, PluginError> {
    let reply = commands::run(command, &args.to_string())?;
    Ok(serde_json::from_str(&reply).unwrap_or(Value::String(reply)))
}

fn flat_pattern(p: &Value) -> Result<String, PluginError> {
    let name = file_name(p, "flat-pattern");
    let all = p["all_bodies"].as_bool().unwrap_or(false);
    let mut args = json!({
        // Arcs and lines only: plasma controllers don't do splines or ellipses.
        "curves": "arcs",
        "units": str_or(p, "units", "inches"),
        "text": str_or(p, "text", "cut"),
        "bend_lines": p["bend_lines"].as_bool().unwrap_or(false),
        "bend_notes": false,
        "hardware_notes": false,
        "layers": "roles",
    });
    if all {
        // `<path>-<body>.dxf` per sheet body.
        args["per_body"] = json!(true);
        args["path"] = json!(format!("grant:inbox/{}", name.trim_end_matches(".dxf")));
    } else {
        args["path"] = json!(format!("grant:inbox/{name}"));
        if let Some(b) = p["body"].as_str().filter(|b| !b.trim().is_empty()) {
            args["body"] = json!(b.trim());
        }
    }
    let r = run("sheet.export_dxf", args)?;
    Ok(json!({"sent": name, "to": "SheetForge inbox", "export": r}).to_string())
}

fn sketch(p: &Value) -> Result<String, PluginError> {
    let name = file_name(p, "sketch");
    let mut args = json!({
        "path": format!("grant:inbox/{name}"),
        "units": str_or(p, "units", "in"),
        // Closed loops as polylines with arc bulges: fewer, cleaner entities.
        "join": true,
        "layers": "roles",
    });
    if let Some(s) = p["sketch"].as_str().filter(|s| !s.trim().is_empty()) {
        args["sketch"] = json!(s.trim());
    }
    let r = run("sketch.export_dxf", args)?;
    Ok(json!({"sent": name, "to": "SheetForge inbox", "export": r}).to_string())
}

fn top_view(p: &Value) -> Result<String, PluginError> {
    let name = file_name(p, "plate");
    let tol = p["tolerance"].as_f64().unwrap_or(0.01).clamp(0.0001, 1.0);
    let args = json!({
        // Straight down, orthographic, model origin at 0,0: the plate's outline and holes.
        "camera": {"target": [0.0, 0.0, 0.0], "yaw": 0.0, "pitch": std::f64::consts::FRAC_PI_2, "distance": 1000.0, "fov": 0.0, "up": "z"},
        "curves": "arcs",
        "hidden": "omit",
        "zero": "origin",
        "section": [],
        "tolerance": tol,
        "path": format!("grant:inbox/{name}"),
    });
    let r = run("file.export_view_dxf", args)?;
    Ok(json!({"sent": name, "to": "SheetForge inbox", "export": r}).to_string())
}

fn invalid(field: &str, reason: impl ToString) -> PluginError {
    PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.to_string() })
}

export!(Plugin);
