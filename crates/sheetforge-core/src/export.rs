//! Exporters: DXF (LWPOLYLINE with bulges, one DXF layer per document layer) and SVG.

use crate::doc::{Document, Units};
use crate::geom::{Contour, Seg};
use std::fmt::Write;

pub fn export_dxf(doc: &Document, units: Units) -> Result<Vec<u8>, String> {
    let mut d = dxf::Drawing::new();
    d.header.version = dxf::enums::AcadVersion::R2000;
    d.header.default_drawing_units = match units {
        Units::Inch => dxf::enums::Units::Inches,
        Units::Mm => dxf::enums::Units::Millimeters,
    };
    let s = 1.0 / units.scale();
    for l in &doc.layers {
        let mut layer = dxf::tables::Layer { name: l.name.clone(), ..Default::default() };
        layer.color = dxf::Color::from_index(aci_for(l.color));
        // (A new drawing has a layer "0" already, and two layers can share a name here.)
        if let Some(k) = d.layers_mut().find(|k| k.name == layer.name) {
            k.color = layer.color;
            continue;
        }
        d.add_layer(layer);
    }
    for e in &doc.entities {
        let lname = doc.layer(e.layer).map(|l| l.name.clone()).unwrap_or_else(|| "0".into());
        for c in &e.contours {
            let mut pl = dxf::entities::LwPolyline::default();
            pl.set_is_closed(c.closed);
            for v in &c.verts {
                pl.vertices.push(dxf::LwPolylineVertex { x: v.p.x * s, y: v.p.y * s, bulge: v.b, ..Default::default() });
            }
            let mut ent = dxf::entities::Entity::new(dxf::entities::EntityType::LwPolyline(pl));
            ent.common.layer = lname.clone();
            d.add_entity(ent);
        }
    }
    let mut buf = Vec::new();
    d.save(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

fn aci_for(rgb: [u8; 3]) -> u8 {
    // Rough mapping onto the 7 basic AutoCAD colours.
    let [r, g, b] = rgb.map(|v| v > 140);
    match (r, g, b) {
        (true, false, false) => 1,
        (true, true, false) => 2,
        (false, true, false) => 3,
        (false, true, true) => 4,
        (false, false, true) => 5,
        (true, false, true) => 6,
        _ => 7,
    }
}

/// SVG path data for a contour (y flipped against `height`, mm units).
pub fn contour_path(c: &Contour, height: f64, minx: f64) -> String {
    let mut s = String::new();
    if c.verts.is_empty() {
        return s;
    }
    let p0 = c.verts[0].p;
    let _ = write!(s, "M{:.4} {:.4}", p0.x - minx, height - p0.y);
    for seg in c.segs() {
        match seg {
            Seg::Line { b, .. } => {
                let _ = write!(s, " L{:.4} {:.4}", b.x - minx, height - b.y);
            }
            Seg::Arc { b, r, sweep, .. } => {
                let large = if sweep.abs() > std::f64::consts::PI { 1 } else { 0 };
                // Y flip reverses orientation: CCW in world = sweep-flag 0 in SVG.
                let sweep_flag = if sweep > 0.0 { 0 } else { 1 };
                let _ = write!(s, " A{r:.4} {r:.4} 0 {large} {sweep_flag} {:.4} {:.4}", b.x - minx, height - b.y);
            }
        }
    }
    if c.closed {
        s.push_str(" Z");
    }
    s
}

pub fn export_svg(doc: &Document) -> String {
    let bb = doc.bbox();
    // A drawing that's one straight line has no width or height: give it a hair of size so
    // viewers still show it.
    let (minx, miny, w, h) = if bb.is_empty() { (0.0, 0.0, 10.0, 10.0) } else { (bb.min.x, bb.min.y, bb.w().max(0.1), bb.h().max(0.1)) };
    let mut s = String::new();
    let _ = writeln!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.4}mm" height="{h:.4}mm" viewBox="0 0 {w:.4} {h:.4}">"#
    );
    for l in &doc.layers {
        let [r, g, b] = l.color;
        let _ = writeln!(s, r##"  <g id="{}" fill="none" stroke="#{r:02x}{g:02x}{b:02x}" stroke-width="0.2">"##, xml_escape(&l.name));
        for e in doc.entities.iter().filter(|e| e.layer == l.id) {
            for c in &e.contours {
                let _ = writeln!(s, r#"    <path d="{}"/>"#, contour_path(c, h + miny, minx));
            }
        }
        s.push_str("  </g>\n");
    }
    // Shapes whose layer is gone (a damaged file) still come out.
    let orphans: Vec<_> = doc.entities.iter().filter(|e| doc.layer(e.layer).is_none()).collect();
    if !orphans.is_empty() {
        s.push_str("  <g id=\"Other\" fill=\"none\" stroke=\"#000000\" stroke-width=\"0.2\">\n");
        for e in orphans {
            for c in &e.contours {
                let _ = writeln!(s, r#"    <path d="{}"/>"#, contour_path(c, h + miny, minx));
            }
        }
        s.push_str("  </g>\n");
    }
    s.push_str("</svg>\n");
    s
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::v2;
    use crate::import::{ImportOpts, import_dxf_bytes, import_svg};

    #[test]
    fn dxf_round_trip() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::circle(v2(10.0, 10.0), 5.0)], None);
        d.add_entity(l, vec![Contour::rounded_rect(v2(0.0, 0.0), v2(50.0, 25.0), 3.0)], None);
        let bytes = export_dxf(&d, Units::Inch).unwrap();
        let imp = import_dxf_bytes(&bytes, &ImportOpts::default()).unwrap();
        assert_eq!(imp.count(), 2);
        let a: f64 = imp.layers.iter().flat_map(|l| l.1.iter()).map(|c| c.area().abs()).sum();
        let want = std::f64::consts::PI * 25.0 + (50.0 * 25.0 - (4.0 - std::f64::consts::PI) * 9.0);
        assert!((a - want).abs() < 1e-3, "{a} vs {want}");
    }

    #[test]
    fn svg_round_trip() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::circle(v2(10.0, 10.0), 5.0)], None);
        let s = export_svg(&d);
        let imp = import_svg(s.as_bytes(), None, &ImportOpts::default()).unwrap();
        assert_eq!(imp.count(), 1);
        let a = imp.layers[0].1[0].area().abs();
        assert!((a - std::f64::consts::PI * 25.0).abs() < 0.05, "{a}");
    }
}
