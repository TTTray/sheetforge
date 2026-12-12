//! Generative design scripts (Rhai). A script calls drawing functions in document units and the
//! shapes it makes are added to the drawing as one group.
//!
//! ```text
//! // Sunflower of holes
//! let n = 300;
//! for i in 0..n {
//!     let a = i * 137.508.to_radians();
//!     let r = 0.35 * sqrt(i);
//!     circle(6 + r * cos(a), 6 + r * sin(a), 0.12 + i * 0.0006);
//! }
//! ```

use crate::doc::Units;
use crate::geom::{Contour, V2, v2};
use crate::text::{FontLib, TextSpec};
use rhai::{Array, Dynamic, Engine, EvalAltResult};
use std::cell::RefCell;
use std::rc::Rc;

pub struct ScriptOutput {
    pub contours: Vec<Contour>,
    pub log: Vec<String>,
}

fn f(d: &Dynamic) -> f64 {
    if let Ok(x) = d.as_float() {
        x
    } else if let Ok(i) = d.as_int() {
        i as f64
    } else {
        0.0
    }
}

pub const EXAMPLES: &[(&str, &str)] = &[
    (
        "Sunflower (phyllotaxis)",
        r#"// Golden-angle spiral of holes inside a disc
let cx = 7.0; let cy = 7.0;
circle(cx, cy, 13.0);           // the plate
let n = 260;
for i in 1..n {
    let a = i * 137.508.to_radians();
    let r = 0.36 * sqrt(i);
    circle(cx + r * cos(a), cy + r * sin(a), 0.10 + i * 0.0009);
}
"#,
    ),
    (
        "Sunburst slots",
        r#"// Radial slots around a hub
let cx = 6.0; let cy = 6.0;
circle(cx, cy, 11.5);
circle(cx, cy, 1.0);
let n = 36;
for i in 0..n {
    let a = i * 360.0 / n;
    let r0 = 1.4; let r1 = 5.0 - (i % 2) * 1.2;
    slot(cx + r0 * cos(a.to_radians()), cy + r0 * sin(a.to_radians()),
         cx + r1 * cos(a.to_radians()), cy + r1 * sin(a.to_radians()), 0.22);
}
"#,
    ),
    (
        "Halftone gradient",
        r#"// Holes that grow left to right — classic halftone panel
rect(0, 0, 16, 8);
let pitch = 0.5;
for ix in 1..32 {
    for iy in 1..16 {
        let x = ix * pitch; let y = iy * pitch;
        let d = 0.05 + 0.4 * (x / 16.0) * (0.6 + 0.4 * sin(y * 0.8));
        if d > 0.08 { circle(x, y, d); }
    }
}
"#,
    ),
    (
        "Rose curve",
        r#"// r = cos(k θ) rose, cut as one closed path, plus a plate
let k = 5.0; let R = 5.0; let cx = 6.0; let cy = 6.0;
circle(cx, cy, 12.0);
let pts = [];
let n = 720;
for i in 0..n {
    let t = i * 3.14159265 * 2.0 / n;
    let r = R * (0.25 + 0.75 * abs(cos(k * t)));
    pts.push([cx + r * cos(t), cy + r * sin(t)]);
}
poly(pts, true);
"#,
    ),
    (
        "Spiral text",
        r#"// Text around a circle with stars between
let cx = 6.0; let cy = 6.0;
circle(cx, cy, 12.0);
circle(cx, cy, 7.0);
text_arc("MAKE SPARKS FLY", cx, cy, 0.8, 4.2);
for i in 0..8 {
    let a = (i * 45.0 + 22.5).to_radians();
    star(cx + 2.0 * cos(a), cy + 2.0 * sin(a), 0.5, 5, 0.45);
}
"#,
    ),
];

/// Most shapes and text items one script may draw.
const MAX_SHAPES: usize = 200_000;
const MAX_TEXTS: usize = 2_000;

/// Most points all of a script's shapes may have together (memory stays bounded).
const MAX_POINTS: usize = 5_000_000;

/// Add a drawn shape: skipped past the limit, or if it has impossible coordinates (every point
/// is checked: a bounding box quietly skips NaN).
fn keep(out: &mut Vec<Contour>, c: Contour) {
    if out.len() < MAX_SHAPES && crate::doc::contour_ok(&c) {
        out.push(c);
    }
}

/// Count `n` more points against the script's budget; past it the script stops with a message.
fn spend(points: &std::cell::Cell<usize>, n: usize) -> Result<(), Box<EvalAltResult>> {
    let total = points.get().saturating_add(n);
    if total > MAX_POINTS {
        return Err(format!("the script made too many points (over {MAX_POINTS}): fewer or simpler shapes").into());
    }
    points.set(total);
    Ok(())
}

/// Run a script. `fonts` enables text().
pub fn run(src: &str, units: Units, fonts: Option<&FontLib>) -> Result<ScriptOutput, String> {
    let out: Rc<RefCell<Vec<Contour>>> = Rc::new(RefCell::new(vec![]));
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(vec![]));
    let s = units.scale();
    let p = move |x: &Dynamic, y: &Dynamic| v2(f(x) * s, f(y) * s);
    let mut engine = Engine::new();
    engine.set_max_operations(80_000_000);
    engine.set_max_expr_depths(128, 64);
    // Scripts draw shapes and nothing else: no loading other script files from disk, and no
    // giant strings / arrays / maps that would eat all the memory.
    engine.set_module_resolver(rhai::module_resolvers::DummyModuleResolver::new());
    engine.set_max_string_size(1_000_000);
    engine.set_max_array_size(1_000_000);
    engine.set_max_map_size(100_000);
    engine.set_max_call_levels(64);

    // Math helpers that accept ints or floats.
    engine.register_fn("sin", |x: Dynamic| f(&x).sin());
    engine.register_fn("cos", |x: Dynamic| f(&x).cos());
    engine.register_fn("tan", |x: Dynamic| f(&x).tan());
    engine.register_fn("sqrt", |x: Dynamic| f(&x).sqrt());
    engine.register_fn("abs", |x: Dynamic| f(&x).abs());
    engine.register_fn("atan2", |y: Dynamic, x: Dynamic| f(&y).atan2(f(&x)));
    engine.register_fn("pow", |x: Dynamic, y: Dynamic| f(&x).powf(f(&y)));
    engine.register_fn("rad", |x: Dynamic| f(&x).to_radians());
    engine.register_fn("deg", |x: Dynamic| f(&x).to_degrees());
    engine.register_fn("min", |a: Dynamic, b: Dynamic| f(&a).min(f(&b)));
    engine.register_fn("max", |a: Dynamic, b: Dynamic| f(&a).max(f(&b)));
    let seed = Rc::new(RefCell::new(0x2545F4914F6CDD1Du64));
    {
        let seed = seed.clone();
        engine.register_fn("rand", move || {
            let mut x = *seed.borrow();
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *seed.borrow_mut() = x;
            (x >> 11) as f64 / (1u64 << 53) as f64
        });
    }
    {
        let seed = seed.clone();
        engine.register_fn("seed", move |v: i64| *seed.borrow_mut() = (v as u64).wrapping_mul(0x9E3779B97F4A7C15) | 1);
    }
    {
        let log = log.clone();
        // Keep a script's printing from filling memory: the first 1000 lines, 500 characters each.
        engine.on_print(move |t| {
            let mut l = log.borrow_mut();
            if l.len() < 1000 {
                l.push(t.chars().take(500).collect());
            } else if l.len() == 1000 {
                l.push("… (more output not shown)".into());
            }
        });
    }
    {
        // debug() too: Rhai's default prints to stdout, which is the MCP server's message channel.
        let log = log.clone();
        engine.on_debug(move |t, _src, _pos| {
            let mut l = log.borrow_mut();
            if l.len() < 1000 {
                l.push(t.chars().take(500).collect());
            } else if l.len() == 1000 {
                l.push("… (more output not shown)".into());
            }
        });
    }

    let points: Rc<std::cell::Cell<usize>> = Rc::new(std::cell::Cell::new(0));
    macro_rules! reg {
        ($name:expr, |$($a:ident),*| $body:expr) => {{
            let out = out.clone();
            let points = points.clone();
            engine.register_fn($name, move |$($a: Dynamic),*| -> Result<(), Box<EvalAltResult>> {
                // Checked before building, so a loop of huge polygons stops instead of grinding.
                spend(&points, 0)?;
                let c: Contour = $body;
                spend(&points, c.verts.len())?;
                keep(&mut out.borrow_mut(), c);
                Ok(())
            });
        }};
    }
    reg!("circle", |x, y, d| Contour::circle(p(&x, &y), f(&d) * s / 2.0));
    reg!("rect", |x, y, w, h| Contour::rect(p(&x, &y), p(&x, &y) + v2(f(&w) * s, f(&h) * s)));
    reg!("rrect", |x, y, w, h, r| Contour::rounded_rect(p(&x, &y), p(&x, &y) + v2(f(&w) * s, f(&h) * s), f(&r) * s));
    reg!("line", |x1, y1, x2, y2| Contour::line(p(&x1, &y1), p(&x2, &y2)));
    reg!("polygon", |x, y, r, n| Contour::polygon(p(&x, &y), f(&r) * s, f(&n) as usize, 0.0));
    reg!("star", |x, y, r, n, ratio| Contour::star(p(&x, &y), f(&r) * s, f(&r) * s * f(&ratio), f(&n) as usize, std::f64::consts::FRAC_PI_2));
    reg!("slot", |x1, y1, x2, y2, w| Contour::slot(p(&x1, &y1), p(&x2, &y2), f(&w) * s / 2.0));
    reg!("ellipse", |x, y, rx, ry| Contour::ellipse(p(&x, &y), f(&rx) * s, f(&ry) * s, 0.0));
    reg!("arc", |x, y, r, a0, sweep| Contour::arc(p(&x, &y), f(&r) * s, f(&a0).to_radians(), f(&sweep).to_radians()));
    {
        let out = out.clone();
        let points = points.clone();
        engine.register_fn("poly", move |pts: Array, closed: bool| -> Result<(), Box<EvalAltResult>> {
            spend(&points, pts.len())?;
            let v: Vec<V2> = pts
                .iter()
                .filter_map(|q| {
                    let a = q.clone().into_array().ok()?;
                    Some(p(a.first()?, a.get(1)?))
                })
                .collect();
            if v.len() >= 2 {
                keep(&mut out.borrow_mut(), crate::curves::fit_arcs(&v, closed, 0.01));
            }
            Ok(())
        });
    }
    // Text needs fonts; collect requests and lay them out after the script runs.
    let texts: Rc<RefCell<Vec<TextSpec>>> = Rc::new(RefCell::new(vec![]));
    {
        let texts = texts.clone();
        engine.register_fn("text", move |t: &str, x: Dynamic, y: Dynamic, size: Dynamic| {
            let mut tx = texts.borrow_mut();
            if tx.len() < MAX_TEXTS {
                tx.push(TextSpec { text: t.chars().take(500).collect(), pos: p(&x, &y), size: f(&size) * s, ..Default::default() });
            }
        });
    }
    {
        let texts = texts.clone();
        engine.register_fn("text_arc", move |t: &str, x: Dynamic, y: Dynamic, size: Dynamic, r: Dynamic| {
            let mut tx = texts.borrow_mut();
            if tx.len() < MAX_TEXTS {
                tx.push(TextSpec { text: t.chars().take(500).collect(), pos: p(&x, &y), size: f(&size) * s, arc_radius: f(&r) * s, align: crate::text::Align::Center, ..Default::default() });
            }
        });
    }

    engine.run(src).map_err(|e: Box<EvalAltResult>| format!("{e}"))?;
    let mut contours = out.borrow().clone();
    if contours.len() >= MAX_SHAPES {
        log.borrow_mut().push(format!("Stopped at {MAX_SHAPES} shapes"));
    }
    let pending = texts.borrow().clone();
    if !pending.is_empty() {
        match fonts {
            Some(fl) => {
                // Text goes through the same checks as other shapes (shape limit, real numbers).
                for t in pending {
                    if !(t.pos.x.is_finite() && t.pos.y.is_finite() && t.size.is_finite() && t.size > 0.0 && t.arc_radius.is_finite()) {
                        continue;
                    }
                    for c in fl.layout(&t) {
                        keep(&mut contours, c);
                    }
                }
            }
            None => log.borrow_mut().push("text() needs fonts; none loaded".into()),
        }
    }
    let log = log.borrow().clone();
    Ok(ScriptOutput { contours, log })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_run() {
        for (name, src) in EXAMPLES {
            let r = run(src, Units::Inch, None);
            assert!(r.is_ok(), "{name}: {:?}", r.err());
            assert!(!r.unwrap().contours.is_empty(), "{name}");
        }
    }

    #[test]
    fn ints_and_floats() {
        let r = run("circle(1, 2, 0.5); rect(0, 0, 3, 2.5);", Units::Inch, None).unwrap();
        assert_eq!(r.contours.len(), 2);
        assert!((r.contours[0].bbox().w() - 12.7).abs() < 1e-9);
    }

    #[test]
    fn runaway_loop_is_stopped() {
        assert!(run("loop { }", Units::Inch, None).is_err());
    }

    #[test]
    fn hostile_scripts_stay_bounded() {
        // A huge arc sweep is one circle, not billions of points.
        let r = run("arc(0, 0, 1, 0, 1e12);", Units::Inch, None).unwrap();
        assert!(r.contours[0].verts.len() < 10);
        // Printing forever is capped.
        let r = run("for i in 0..5000 { print(i); }", Units::Inch, None).unwrap();
        assert!(r.log.len() <= 1001);
        // debug() goes to the log too, never to stdout (the MCP channel).
        let r = run("debug(42);", Units::Inch, None).unwrap();
        assert_eq!(r.log.len(), 1);
        // Too many points stops the script with a message instead of eating all the memory.
        let Err(e) = run("for i in 0..2000 { polygon(0, 0, 1, 10000); }", Units::Inch, None) else { panic!("should stop") };
        assert!(e.contains("too many points"), "{e}");
        // NaN points are dropped, not stored.
        let r = run("line(0, 0, sqrt(-1.0), 0);", Units::Inch, None).unwrap();
        assert!(r.contours.is_empty());
    }

}
