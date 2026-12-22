//! What to show a person: the design check, a printable job sheet, pictures and exports.

use super::args::{choice, flag, text};
use super::{Call, Command, Effect::*, cmd, write_out};
use crate::cam;
use crate::check::{Level, job_check};
use crate::doc::Document;
use crate::geom::{BBox, V2, v2};
use crate::library::Library;
use serde_json::{Value, json};
use std::path::Path;

pub static COMMANDS: &[Command] = &[
    cmd("export", Reads, "Export the drawing as DXF or SVG.", &[text("path", "").required(), choice("format", &["dxf", "svg"], "Left out = by the file's name.")], export),
    cmd("job_sheet", Reads, "Write a printable job sheet (HTML): picture, machine, cut settings, time, pierces and checks.", &[text("path", "").required(), text("title", "")], |c| {
        let html = job_sheet_html(c.doc, c.lib, c.a.text("title").unwrap_or("SheetForge job"));
        written(c, &["html", "htm"], html.as_bytes())
    }),
    cmd("preview_svg", Reads, "Draw the shapes and the toolpath to an SVG file, for a quick look.", &[text("path", "").required(), flag("toolpath", "false = only the shapes.")], |c| {
        let svg = preview_svg(c.doc, c.a.flag("toolpath").unwrap_or(true));
        written(c, &["svg"], svg.as_bytes())
    }),
];

fn written(c: &Call, exts: &[&str], bytes: &[u8]) -> Result<Value, String> {
    let path = c.a.text("path").unwrap_or_default();
    write_out(Path::new(path), exts, bytes)?;
    Ok(json!({"written": path}))
}

fn export(c: &mut Call) -> Result<Value, String> {
    let by_name = Path::new(c.a.text("path").unwrap_or_default()).extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if c.a.choice("format", &["dxf", "svg"]).map_or(by_name, |f| f == "svg") {
        written(c, &["svg"], crate::export::export_svg(c.doc).as_bytes())
    } else {
        written(c, &["dxf"], &crate::export::export_dxf(c.doc, c.doc.units)?)
    }
}

/// The job check as lines of text, worst first.
pub fn design_check(doc: &Document, lib: &Library) -> Vec<String> {
    let found = job_check(doc, &cam::generate(doc), lib);
    let line = |f: &crate::check::Finding| {
        let tag = match f.level {
            Level::Block => "UNSAFE",
            Level::Warn => "warning",
            Level::Info => "note",
        };
        if f.ids.is_empty() { format!("{tag}: {}", f.msg) } else { format!("{tag}: {} (ids {:?})", f.msg, f.ids.iter().take(20).collect::<Vec<_>>()) }
    };
    let mut out: Vec<String> = found.iter().map(line).collect();
    if !found.iter().any(|f| f.level >= Level::Warn) {
        out.push("No problems found in the drawing (still test on scrap)".into());
    }
    out
}

/// A printable page about the job.
pub fn job_sheet_html(doc: &Document, lib: &Library, title: &str) -> String {
    use std::fmt::Write;
    let u = doc.units;
    let tp = cam::generate(doc);
    let m = lib.machine_of(doc).ok();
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
    let checks = design_check(doc, lib);
    h.push_str("<h2>Checks</h2><ul>");
    for c in checks {
        let _ = write!(h, "<li class=\"{}\">{}</li>", if c.starts_with("No problems") { "" } else { "warn" }, esc(&c));
    }
    h.push_str("</ul><p style=\"color:#888\">Generated by SheetForge. Test new programs on scrap first.</p></body></html>");
    h
}

/// A picture of the drawing and its toolpath.
pub fn preview_svg(doc: &Document, with_tp: bool) -> String {
    use crate::export::contour_path;
    use std::fmt::Write;
    let n = doc.sheet_count.max(1);
    let mut bb = BBox::from_pts(V2::ZERO, doc.sheet_origin(n - 1) + v2(doc.sheet.w, doc.sheet.h));
    bb = bb.union(&doc.bbox()).expand(10.0);
    // Sizes of lines and marks are in pixels of the 1000 wide picture, whatever the sheet's size.
    let px = bb.w() / 1000.0;
    let h = bb.max.y;
    let mut s = String::new();
    let _ = writeln!(s, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" width="1000" style="background:#1d2129">"##, bb.min.x, h - bb.max.y, bb.w(), bb.h());
    let mut path = |d: &str, fill: &str, stroke: &str, width: f64, more: &str| {
        let _ = writeln!(s, r##"<path d="{d}" fill="{fill}" stroke="{stroke}" stroke-width="{:.3}"{more}/>"##, width * px);
    };
    let sheet = crate::Contour::rect(V2::ZERO, v2(doc.sheet.w, doc.sheet.h));
    for k in 0..n {
        let place = |c: &crate::Contour| contour_path(&c.transformed(&crate::geom::Xform::translate(doc.sheet_origin(k))), h, 0.0);
        match &doc.sheet.outline {
            None => path(&place(&sheet), "#2c3340", "#56627a", 1.0, ""),
            Some(c) => {
                path(&place(&sheet), "#23272f", "#3a4150", 1.0, "");
                path(&place(c), "#2c3340", "#56627a", 1.0, "");
            }
        }
    }
    for e in &doc.entities {
        let [r, g, b] = doc.layer(e.layer).map(|l| l.color).unwrap_or([200, 200, 200]);
        for c in &e.contours {
            path(&contour_path(c, h, 0.0), "none", &format!("#{r:02x}{g:02x}{b:02x}"), 1.4, "");
        }
    }
    if with_tp {
        let dash = format!(r##" stroke-dasharray="{0:.3} {0:.3}""##, 5.0 * px);
        let mut prev = V2::ZERO;
        for c in &cam::generate(doc).cuts {
            path(&format!("M{:.3} {:.3} L{:.3} {:.3}", prev.x, h - prev.y, c.pierce.x, h - c.pierce.y), "none", "#7b88a3", 0.8, &dash);
            let mut d = format!("M{:.3} {:.3}", c.pierce.x, h - c.pierce.y);
            let mut pts = vec![];
            for seg in c.segs() {
                seg.flatten_into(0.1, &mut pts);
            }
            for q in pts {
                let _ = write!(d, " L{:.3} {:.3}", q.x, h - q.y);
            }
            let col = match c.kind {
                cam::CutKind::Outer => "#d08770",
                cam::CutKind::Hole => "#ebcb8b",
                cam::CutKind::Open => "#b48ead",
            };
            path(&d, "none", col, 1.4, "");
            // Where it pierces: a small ring, drawn as two half circles.
            let r = 2.5 * px;
            path(&format!("M{:.3} {:.3} a{r:.3} {r:.3} 0 1 0 {:.3} 0 a{r:.3} {r:.3} 0 1 0 {:.3} 0", c.pierce.x - r, h - c.pierce.y, 2.0 * r, -2.0 * r), "none", "#ff6b76", 1.2, "");
            prev = c.end();
        }
    }
    s.push_str("</svg>\n");
    s
}
