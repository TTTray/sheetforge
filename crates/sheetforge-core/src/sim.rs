//! Machine simulation ("digital twin"): runs a G-code program the way the table would. It
//! tracks the torch tip's real height above the plate through `G92` offsets, `G38.2`/`G38.4`
//! probing (IHS), pierce and cut heights and retracts, torch on/off (`M3`/`M5`, or `M64`/`M65`) and THC on/off
//! (`H1`/`H0`), so what you watch is what the program will actually do. Programs for controllers
//! that move the torch up and down themselves (QtPlasmaC, Accumove) get those moves from [`Firing`].

use crate::gcode;
use crate::geom::{V2, v2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub fn xy(self) -> V2 {
        v2(self.x, self.y)
    }
    pub fn lerp(self, o: V3, t: f64) -> V3 {
        v3(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t, self.z + (o.z - self.z) * t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    Rapid,
    Feed,
    /// IHS: moving down to touch the plate, or up until the switch lets go.
    Probe,
    Dwell,
}

/// One motion (or pause) of the machine. `z` is the carriage height: the torch tip's height
/// above the plate, or below zero while the floating head is pushed up against the plate.
#[derive(Clone, Debug)]
pub struct Step {
    pub t0: f64,
    pub dur: f64,
    pub a: V3,
    pub b: V3,
    /// Arc: centre and direction (XY), else a straight move.
    pub arc: Option<(V2, bool)>,
    pub kind: StepKind,
    pub torch: bool,
    pub thc: bool,
    /// 0-based line in the program.
    pub line: usize,
    /// mm/min.
    pub feed: f64,
    /// Which torch firing this belongs to (0 = before the first).
    pub cut: usize,
}

impl Step {
    pub fn at(&self, f: f64) -> V3 {
        let f = f.clamp(0.0, 1.0);
        match self.arc {
            None => self.a.lerp(self.b, f),
            Some((c, ccw)) => {
                let (a0, a1) = arc_angles(self.a.xy(), self.b.xy(), c, ccw);
                let r = (self.a.xy() - c).len();
                let ang = a0 + (a1 - a0) * f;
                let p = c + V2::from_angle(ang) * r;
                v3(p.x, p.y, self.a.z + (self.b.z - self.a.z) * f)
            }
        }
    }
    /// The part of the table this step passes over.
    pub fn xy_bbox(&self) -> crate::geom::BBox {
        let mut bb = crate::geom::BBox::from_pts(self.a.xy(), self.b.xy());
        if let Some((c, ccw)) = self.arc {
            let (a0, a1) = arc_angles(self.a.xy(), self.b.xy(), c, ccw);
            let r = (self.a.xy() - c).len();
            let (lo, hi) = (a0.min(a1), a0.max(a1));
            // The quarter points the arc passes are where it reaches furthest.
            let q = std::f64::consts::FRAC_PI_2;
            let mut k = (lo / q).ceil();
            while k * q <= hi {
                let p = c + V2::from_angle(k * q) * r;
                bb = bb.union(&crate::geom::BBox::from_pts(p, p));
                k += 1.0;
            }
        }
        bb
    }
    pub fn xy_len(&self) -> f64 {
        match self.arc {
            None => self.a.xy().dist(self.b.xy()),
            Some((c, ccw)) => {
                let (a0, a1) = arc_angles(self.a.xy(), self.b.xy(), c, ccw);
                (a1 - a0).abs() * (self.a.xy() - c).len()
            }
        }
    }
}

fn arc_angles(a: V2, b: V2, c: V2, ccw: bool) -> (f64, f64) {
    use std::f64::consts::TAU;
    let a0 = (a - c).angle();
    let mut a1 = (b - c).angle();
    if ccw {
        while a1 <= a0 + 1e-9 {
            a1 += TAU;
        }
    } else {
        while a1 >= a0 - 1e-9 {
            a1 -= TAU;
        }
    }
    (a0, a1)
}

/// Torch height on a table with no Z axis, where it's set by hand (mm).
pub const HAND_SET_HEIGHT: f64 = 1.5;

/// Higher than this and the arc never reaches the plate (mm).
const TOO_HIGH: f64 = 12.7;

/// One pierce as a controller that does its own Z moves makes it: probe, go to pierce height,
/// fire, wait, come down to cut height; and back up when the torch goes off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Firing {
    pub pierce: f64,
    pub cut: f64,
    /// Seconds at pierce height.
    pub delay: f64,
}

/// Machine numbers the twin needs.
#[derive(Clone, Debug)]
pub struct TwinParams {
    /// XY rapid speed, mm/min.
    pub rapid_xy: f64,
    /// Z rapid speed, mm/min.
    pub rapid_z: f64,
    /// Floating-head travel: how far the carriage keeps going down after the tip touches the
    /// plate before the IHS switch trips (mm). The post's switch-offset move takes it back up.
    pub float_travel: f64,
    /// Torch height above the plate when the program starts (mm).
    pub start_height: f64,
    /// How far the machine can move. The program is taken to start in the table's corner.
    pub bed: Option<V2>,
    /// For controllers that do the Z moves themselves: each firing, in program order. Empty when
    /// the program moves Z.
    pub firings: Vec<Firing>,
    /// Seconds a controller's own touch-off takes.
    pub touch_off: f64,
}

impl Default for TwinParams {
    fn default() -> Self {
        TwinParams { rapid_xy: 400.0 * 25.4, rapid_z: 100.0 * 25.4, float_travel: 0.02 * 25.4, start_height: 25.4, bed: None, firings: vec![], touch_off: 0.0 }
    }
}

/// Where the machine is and what it's doing at one moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pose {
    /// Torch tip position; z = height above the plate.
    pub pos: V3,
    pub torch: bool,
    pub thc: bool,
    pub line: usize,
    pub feed: f64,
    pub step: usize,
    pub cut: usize,
    pub kind: Option<StepKind>,
}

/// The whole program as timed steps.
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub steps: Vec<Step>,
    pub total: f64,
    pub lines: Vec<String>,
    /// Number of torch firings.
    pub cuts: usize,
    /// Time each firing starts (index = cut − 1).
    pub cut_starts: Vec<f64>,
    pub warnings: Vec<String>,
}

/// A length for a message, in the units the program is in (`scale`: mm per unit).
fn length_in(mm: f64, scale: f64) -> String {
    let (d, u) = if scale > 1.0 { (100.0, "in") } else { (10.0, "mm") };
    // (`+ 0.0` turns -0 into 0.)
    format!("{} {u}", (mm / scale * d).round() / d + 0.0)
}

/// Run a program.
pub fn simulate(gcode: &str, p: &TwinParams) -> Track {
    let mut tr = Track { lines: gcode.lines().map(|l| l.to_string()).collect(), ..Default::default() };
    let mut scale = 1.0; // program units → mm
    let mut abs = true;
    let mut mode = 0i32; // motion mode ×10: 0, 10, 20, 30
    let mut feed = 1000.0; // mm/min
    let mut pos = v3(0.0, 0.0, p.start_height); // z = real height above the plate
    let mut z_off = 0.0; // program Z = real height + z_off
    let mut xy_off = V2::ZERO; // program XY = machine XY + xy_off (G92 X/Y)
    let (mut torch, mut thc) = (false, false);
    let mut cut = 0usize;
    let mut t = 0.0;
    // Each kind of trouble is reported once, where it first happens.
    let mut said: std::collections::HashSet<&str> = Default::default();
    let mut warn = |tr: &mut Track, kind: &'static str, line: usize, msg: String| {
        if said.insert(kind) {
            tr.warnings.push(format!("Line {}: {msg}", line + 1));
        }
    };
    let push = |tr: &mut Track, t: &mut f64, a: V3, b: V3, arc: Option<(V2, bool)>, kind: StepKind, speed: f64, dwell: f64, torch: bool, thc: bool, line: usize, cut: usize, feed: f64| {
        let mut s = Step { t0: *t, dur: 0.0, a, b, arc, kind, torch, thc, line, feed, cut };
        s.dur = if kind == StepKind::Dwell {
            dwell
        } else {
            let len = (s.xy_len().powi(2) + (b.z - a.z).powi(2)).sqrt();
            if len < 1e-9 {
                return;
            }
            len / speed.max(1.0) * 60.0
        };
        *t += s.dur;
        tr.steps.push(s);
    };
    for (ln, raw) in tr.lines.clone().iter().enumerate() {
        let words = gcode::words(raw);
        if words.is_empty() {
            continue;
        }
        let was_on = torch;
        let mut end = false;
        let mut f_word = None;
        let mut gs: Vec<i32> = vec![];
        let (mut x, mut y, mut z, mut i, mut j, mut pw) = (None, None, None, None, None, None);
        // Middle of an arc given as a point.
        let (mut cx, mut cy) = (None, None);
        for on in gcode::torch(&words) {
            torch = on;
            if on {
                cut += 1;
                tr.cut_starts.push(t);
            }
        }
        for &(l, v) in &words {
            match l {
                'G' => gs.push((v * 10.0).round() as i32),
                'X' => x = Some(v),
                'Y' => y = Some(v),
                'Z' => z = Some(v),
                'I' => i = Some(v),
                'J' => j = Some(v),
                'x' => cx = Some(v),
                'y' => cy = Some(v),
                'P' => pw = Some(v),
                'F' => f_word = Some(v),
                'M' => end |= matches!(v as i32, 2 | 30),
                'H' => thc = v as i32 == 1,
                _ => {}
            }
        }
        // Modal settings first (a line can set units and move).
        scale = gcode::units(&words).unwrap_or(scale);
        for &g in &gs {
            match g {
                900 => abs = true,
                910 => abs = false,
                0 | 10 | 20 | 30 => mode = g,
                _ => {}
            }
        }
        if let Some(f) = f_word {
            feed = f * scale;
        }
        if torch && !was_on {
            if let Some(f) = p.firings.get(cut - 1) {
                // The controller's own touch-off: down to the plate, then up to pierce height.
                let on = v3(pos.x, pos.y, 0.0);
                let up = v3(pos.x, pos.y, f.pierce);
                let down = v3(pos.x, pos.y, f.cut);
                push(&mut tr, &mut t, pos, on, None, StepKind::Probe, p.rapid_z, 0.0, false, thc, ln, cut, feed);
                push(&mut tr, &mut t, on, on, None, StepKind::Dwell, 1.0, p.touch_off, false, thc, ln, cut, feed);
                push(&mut tr, &mut t, on, up, None, StepKind::Rapid, p.rapid_z, 0.0, false, thc, ln, cut, feed);
                if let Some(s) = tr.cut_starts.last_mut() {
                    *s = t;
                }
                push(&mut tr, &mut t, up, up, None, StepKind::Dwell, 1.0, f.delay, true, thc, ln, cut, feed);
                push(&mut tr, &mut t, up, down, None, StepKind::Feed, p.rapid_z, 0.0, true, thc, ln, cut, feed);
                pos = down;
            }
            if pos.z > TOO_HIGH {
                warn(&mut tr, "high", ln, format!("the torch fires {} above the plate, too high for the arc to reach it", length_in(pos.z, scale)));
            }
        } else if was_on && !torch && !p.firings.is_empty() {
            let up = v3(pos.x, pos.y, p.start_height);
            push(&mut tr, &mut t, pos, up, None, StepKind::Rapid, p.rapid_z, 0.0, false, thc, ln, cut, feed);
            pos = up;
        }
        if end {
            // Anything after the end of the program (Langmuir's "(PS100)" lines) isn't run.
            break;
        }
        if gs.contains(&40) {
            let secs = pw.unwrap_or(0.0);
            push(&mut tr, &mut t, pos, pos, None, StepKind::Dwell, 1.0, secs, torch, thc, ln, cut, feed);
            continue;
        }
        if gs.contains(&920) {
            // G92: the current position now reads as the given values.
            if let Some(v) = z {
                z_off = v * scale - pos.z;
            }
            if x.is_some() || y.is_some() {
                let cur = pos.xy() + xy_off;
                xy_off = v2(x.map(|v| v * scale).unwrap_or(cur.x), y.map(|v| v * scale).unwrap_or(cur.y)) - pos.xy();
            }
            continue;
        }
        let target = |pos: V3| -> V3 {
            let cur_prog = pos.xy() + xy_off;
            let px = x.map(|v| if abs { v * scale } else { cur_prog.x + v * scale }).unwrap_or(cur_prog.x);
            let py = y.map(|v| if abs { v * scale } else { cur_prog.y + v * scale }).unwrap_or(cur_prog.y);
            let pz = z.map(|v| if abs { v * scale } else { pos.z + z_off + v * scale }).map(|zz| zz - z_off).unwrap_or(pos.z);
            v3(px - xy_off.x, py - xy_off.y, pz)
        };
        // G38.2 (LinuxCNC, FireControl) and G31 (Mach and others) both probe toward the plate.
        let probe_down = gs.contains(&382) || gs.contains(&310);
        if probe_down || gs.contains(&384) {
            // Probing on Z. Down: the tip stops on the plate and the carriage keeps going until the
            // float switch trips (−float travel). Up: the switch lets go straight away.
            let goal = target(pos);
            let b = if probe_down { v3(pos.x, pos.y, goal.z.max(-p.float_travel)) } else { pos };
            if !probe_down {
                push(&mut tr, &mut t, pos, pos, None, StepKind::Dwell, 1.0, 0.1, torch, thc, ln, cut, feed);
                continue;
            }
            push(&mut tr, &mut t, pos, b, None, StepKind::Probe, feed, 0.0, torch, thc, ln, cut, feed);
            pos = b;
            continue;
        }
        // An arc with only I/J (no end point) is a full circle back to where it started.
        let full_circle = matches!(mode, 20 | 30) && (i.is_some() || j.is_some() || cx.is_some() || cy.is_some());
        if x.is_none() && y.is_none() && z.is_none() && !full_circle {
            continue;
        }
        let mut b = target(pos);
        if b.z < -p.float_travel - 1e-6 {
            warn(&mut tr, "crash", ln, format!("the torch would go {} into the plate", length_in(-b.z - p.float_travel, scale)));
        }
        b.z = b.z.max(-p.float_travel);
        let travels = pos.xy().dist(b.xy()) > 1e-6 || full_circle;
        if travels && mode == 0 && torch {
            warn(&mut tr, "rapid", ln, "a rapid move with the torch on".into());
        }
        if travels && !torch && pos.z.max(b.z) < 1e-6 {
            warn(&mut tr, "drag", ln, "the torch is dragged along the plate".into());
        }
        match mode {
            20 | 30 => {
                let by = pos.xy() + v2(i.unwrap_or(0.0), j.unwrap_or(0.0)) * scale;
                let c = v2(cx.map_or(by.x, |v| v * scale - xy_off.x), cy.map_or(by.y, |v| v * scale - xy_off.y));
                push(&mut tr, &mut t, pos, b, Some((c, mode == 30)), StepKind::Feed, feed, 0.0, torch, thc, ln, cut, feed);
            }
            10 => push(&mut tr, &mut t, pos, b, None, StepKind::Feed, feed, 0.0, torch, thc, ln, cut, feed),
            _ => {
                let xy_only = (b.z - pos.z).abs() < 1e-9;
                let z_only = pos.xy().dist(b.xy()) < 1e-9;
                let speed = if z_only { p.rapid_z } else if xy_only { p.rapid_xy } else { p.rapid_z.min(p.rapid_xy) };
                push(&mut tr, &mut t, pos, b, None, StepKind::Rapid, speed, 0.0, torch, thc, ln, cut, feed);
            }
        }
        if let Some(bed) = p.bed {
            let moved = tr.steps.last().filter(|s| s.line == ln).map(|s| s.xy_bbox()).unwrap_or_else(|| crate::geom::BBox::from_pts(b.xy(), b.xy()));
            const EPS: f64 = 0.01;
            if moved.max.x > bed.x + EPS || moved.max.y > bed.y + EPS {
                warn(&mut tr, "far", ln, format!("the torch goes to X {}, Y {}, but the table ends at X {}, Y {}", length_in(moved.max.x, scale), length_in(moved.max.y, scale), length_in(bed.x, scale), length_in(bed.y, scale)));
            }
            if moved.min.x < -EPS || moved.min.y < -EPS {
                warn(&mut tr, "zero", ln, format!("the torch goes to X {}, Y {}, behind the program's zero: start at least that far in from the table's corner", length_in(moved.min.x.min(0.0), scale), length_in(moved.min.y.min(0.0), scale)));
            }
        }
        pos = b;
    }
    if torch {
        let ln = tr.lines.len().saturating_sub(1);
        warn(&mut tr, "on", ln, "the program ends with the torch still on".into());
    }
    tr.total = t;
    tr.cuts = cut;
    tr
}

impl Track {
    /// Index of the step running at time `t`.
    pub fn step_at(&self, t: f64) -> Option<usize> {
        if self.steps.is_empty() {
            return None;
        }
        let k = self.steps.partition_point(|s| s.t0 <= t);
        Some(k.saturating_sub(1).min(self.steps.len() - 1))
    }

    pub fn pose(&self, t: f64) -> Pose {
        let Some(k) = self.step_at(t) else { return Pose::default() };
        let s = &self.steps[k];
        let f = if s.dur > 0.0 { (t - s.t0) / s.dur } else { 1.0 };
        let done = t >= self.total;
        Pose {
            pos: {
                let mut q = if done { self.steps.last().map(|l| l.b).unwrap_or_default() } else { s.at(f) };
                q.z = q.z.max(0.0); // the tip can't go below the plate; the head floats instead
                q
            },
            torch: s.torch && !done,
            thc: s.thc && !done,
            line: s.line,
            feed: if s.kind == StepKind::Rapid { 0.0 } else { s.feed },
            step: k,
            cut: s.cut,
            kind: (!done).then_some(s.kind),
        }
    }

    /// Paths burnt so far (torch on, moving at plate height), as XY polylines.
    pub fn burnt(&self, t: f64) -> Vec<Vec<V2>> {
        let mut out: Vec<Vec<V2>> = vec![];
        let mut cur: Vec<V2> = vec![];
        for s in &self.steps {
            if s.t0 > t {
                break;
            }
            let cutting = s.torch && s.kind == StepKind::Feed && s.a.z < TOO_HIGH && s.xy_len() > 1e-9;
            if !cutting {
                if cur.len() > 1 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
                continue;
            }
            let f_end = if s.dur > 0.0 { ((t - s.t0) / s.dur).min(1.0) } else { 1.0 };
            let n = if s.arc.is_some() { ((s.xy_len() / 2.0).ceil() as usize).clamp(2, 64) } else { 1 };
            if cur.is_empty() {
                cur.push(s.a.xy());
            }
            for k in 1..=n {
                let f = k as f64 / n as f64;
                if f > f_end {
                    cur.push(s.at(f_end).xy());
                    break;
                }
                cur.push(s.at(f).xy());
            }
        }
        if cur.len() > 1 {
            out.push(cur);
        }
        out
    }

    /// Time at which the program reaches `line` (first step on it).
    pub fn time_of_line(&self, line: usize) -> Option<f64> {
        self.steps.iter().find(|s| s.line >= line).map(|s| s.t0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accumove_dialect_runs_too() {
        let g = "'M64 X99\nG70\nG90\nM06 T1\nG00 X1 Y1\nM64\nG01 X3 Y1 F200\nG03 X3 Y3 CX3 CY2\nG03 X3 Y1 I0 J-1\nM65\nM02\nG00 X99\n";
        let f = Firing { pierce: 3.8, cut: 1.5, delay: 0.5 };
        let tr = simulate(g, &TwinParams { bed: Some(v2(1250.0, 1250.0)), start_height: 25.4, firings: vec![f], ..Default::default() });
        assert!(tr.warnings.is_empty(), "{:?}", tr.warnings);
        assert_eq!(tr.cuts, 1);
        let cut: f64 = tr.steps.iter().filter(|s| s.torch && s.kind == StepKind::Feed).map(|s| s.xy_len()).sum();
        assert!((cut / 25.4 - 2.0 - std::f64::consts::TAU).abs() < 1e-6, "{}", cut / 25.4);
        assert!(tr.steps.iter().filter(|s| s.torch && s.xy_len() > 1.0).all(|s| s.a.z == 1.5 && s.feed == 200.0 * 25.4));
    }

    #[test]
    fn firecontrol_probe_and_heights() {
        // The FireControl post's pierce block, in inches.
        let g = "G20\nG90\nG0 X1 Y1\nG92 Z0.\nG38.2 Z-5.0 F100.0\nG38.4 Z0.5 F20.0\nG92 Z0.\nG0 Z0.02\nG92 Z0.\nG0 Z0.15\nM3\nG4 P0.5\nG1 Z0.06 F50\nH1\nG1 X3 Y1 F220\nG2 X3 Y3 I0 J1\nH0\nM5\nG0 Z1.0\nM30\n";
        let p = TwinParams::default();
        let tr = simulate(g, &p);
        assert!(tr.warnings.is_empty(), "{:?}", tr.warnings);
        assert_eq!(tr.cuts, 1);
        // The probe pushes the floating head up by its travel; the tip sits on the plate.
        let probe = tr.steps.iter().find(|s| s.kind == StepKind::Probe).unwrap();
        assert!((probe.b.z + p.float_travel).abs() < 1e-9);
        assert!(tr.pose(probe.t0 + probe.dur).pos.z.abs() < 1e-9);
        // After the switch-offset move and re-zero, program Z is the real tip height: the pierce
        // happens at exactly 0.15" and the cut at exactly 0.06".
        let pierce = tr.steps.iter().find(|s| s.kind == StepKind::Dwell && s.torch).unwrap();
        assert!((pierce.a.z - 0.15 * 25.4).abs() < 1e-6, "{}", pierce.a.z);
        let cut = tr.steps.iter().find(|s| s.kind == StepKind::Feed && s.arc.is_none() && s.xy_len() > 1.0).unwrap();
        assert!(cut.torch && cut.thc);
        assert!((cut.a.z - 0.06 * 25.4).abs() < 1e-6, "{}", cut.a.z);
        // Arc: a half circle of radius 1 in.
        let arc = tr.steps.iter().find(|s| s.arc.is_some()).unwrap();
        assert!((arc.xy_len() - std::f64::consts::PI * 25.4).abs() < 1e-6);
        let mid = arc.at(0.5);
        // Clockwise from (3,1) to (3,3) around (3,2) passes the left side, (2,2).
        assert!((mid.x - 2.0 * 25.4).abs() < 1e-6 && (mid.y - 2.0 * 25.4).abs() < 1e-6, "{mid:?}");
        // Burnt path covers the line and the arc.
        let burnt = tr.burnt(tr.total);
        let len: f64 = burnt.iter().map(|p| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
        assert!((len - (2.0 * 25.4 + std::f64::consts::PI * 25.4)).abs() < 1.0, "{len}");
        // Pose mid-cut.
        let pz = tr.pose(cut.t0 + cut.dur / 2.0);
        assert!(pz.torch && pz.thc && (pz.pos.x - 2.0 * 25.4).abs() < 1e-6);
        let end = tr.pose(tr.total + 1.0);
        assert!(!end.torch);
    }

    #[test]
    fn dangerous_programs_are_called_out() {
        let bed = TwinParams { bed: Some(v2(100.0, 100.0)), start_height: 1.5, ..Default::default() };
        let run = |g: &str, p: &TwinParams| simulate(g, p).warnings.join("\n");
        assert_eq!(run("G21 G90\nG0 X10 Y10\nM3\nG1 X20 F1000\nM5\nM30\n", &bed), "");
        assert!(run("G21 G90\nG0 X10 Y10\nM3\nG0 X20\nM5\n", &bed).contains("Line 4: a rapid move with the torch on"));
        assert!(run("G21 G90\nG0 X10 Y10\nM3\nG1 X20 F1000\n", &bed).contains("still on"));
        assert!(run("G21 G90\nG0 X150 Y10\n", &bed).contains("table ends"));
        assert!(run("G21 G90\nG0 X-4 Y10\n", &bed).contains("X -4 mm, Y 0 mm, behind the program's zero"));
        // In the program's own units.
        assert!(run("G20 G90\nG0 X-0.5 Y1\n", &bed).contains("X -0.5 in, Y 0 in, behind the program's zero"));
        // An arc that only bulges past the edge.
        assert!(run("G21 G90\nG0 X95 Y40\nM3\nG3 X95 Y60 I0 J10 F1000\nM5\n", &bed).contains("table ends"));
        assert!(run("G21 G90\nG0 X10 Y10 Z30\nM3\nG1 X20 F1000\nM5\n", &bed).contains("30 mm above the plate"));
        assert!(run("G21 G90\nG0 X10 Y10 Z0\nG0 X20\n", &bed).contains("dragged"));
        // Nothing runs after the end of the program.
        let tr = simulate("G21 G90\nG0 X10 Y10\nM30\nG0 X500\nM3\n", &bed);
        assert!(tr.warnings.is_empty() && tr.cuts == 0 && tr.steps.len() == 1, "{:?}", tr.warnings);
        // Units and feed on one line: the feed is in the new units.
        let tr = simulate("G20 G1 X1 F60\n", &TwinParams::default());
        assert!((tr.total - 1.0).abs() < 1e-9, "{}", tr.total);
    }

    #[test]
    fn real_program_runs_clean() {
        let mut d = crate::Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![crate::Contour::rect(v2(10.0, 10.0), v2(110.0, 60.0)), crate::Contour::circle(v2(60.0, 35.0), 10.0)], None);
        d.operations.push(crate::cam::Operation::default());
        let tp = crate::cam::generate(&d);
        let m = crate::library::builtin_machines().remove(0);
        let post = crate::post::builtin_posts().into_iter().find(|p| p.name.contains("FireControl")).unwrap();
        let g = post.run(&crate::post::PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
        let tr = simulate(&g, &TwinParams::default());
        assert!(tr.warnings.is_empty(), "{:?}", tr.warnings);
        assert_eq!(tr.cuts, 2);
        // The cut length the twin sees matches CAM's (within lead/overcut rounding).
        let burnt: f64 = tr.burnt(tr.total).iter().map(|p| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
        let cam: f64 = tp.cuts.iter().map(|c| c.length()).sum();
        assert!((burnt - cam).abs() < cam * 0.02, "twin {burnt} vs cam {cam}");
    }

    #[test]
    fn no_z_machine_cuts_at_set_height() {
        let mut d = crate::Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![crate::Contour::rect(v2(10.0, 10.0), v2(60.0, 40.0))], None);
        d.operations.push(crate::cam::Operation::default());
        let tp = crate::cam::generate(&d);
        let m = crate::library::builtin_machines().into_iter().find(|m| !m.has_z).unwrap();
        let post = crate::post::builtin_posts().into_iter().find(|p| p.name == m.post).unwrap();
        let g = post.run(&crate::post::PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
        let tr = simulate(&g, &TwinParams { start_height: 1.5, ..Default::default() });
        assert_eq!(tr.cuts, 1);
        let burnt: f64 = tr.burnt(tr.total).iter().map(|p| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
        assert!(burnt > 150.0, "{burnt}");
    }

    #[test]
    fn g31_probing_is_not_a_crash_and_ij_circles_are_cut() {
        // The Generic Z post probes with G31: that stops on the plate, it isn't a plunge into it.
        let mut d = crate::Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![crate::Contour::rect(v2(10.0, 10.0), v2(60.0, 40.0))], None);
        d.operations.push(crate::cam::Operation::default());
        let tp = crate::cam::generate(&d);
        let m = crate::library::builtin_machines().into_iter().find(|m| m.has_z).unwrap();
        let post = crate::post::builtin_posts().into_iter().find(|p| p.name.contains("Generic")).unwrap();
        let g = post.run(&crate::post::PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
        assert!(g.contains("G31"));
        let tr = simulate(&g, &TwinParams::default());
        assert!(tr.warnings.is_empty(), "{:?}", tr.warnings);
        // A full circle written with only I/J (other CAM programs do this).
        let g = "G21 G90\nG0 X20 Y10 Z1.5\nM3\nG2 I-10 J0 F1000\nM5\n";
        let tr = simulate(g, &TwinParams { start_height: 1.5, ..Default::default() });
        let burnt: f64 = tr.burnt(tr.total).iter().map(|p| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>()).sum();
        assert!((burnt - std::f64::consts::TAU * 10.0).abs() < 1.0, "{burnt}");
    }
}

#[cfg(test)]
mod perf {
    use super::*;

    /// `cargo test --release -p sheetforge-core perf_report -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn perf_report() {
        use std::time::Instant;
        let mut d = crate::Document::default();
        d.sheet.w = 48.0 * 25.4;
        d.sheet.h = 30.0 * 25.4;
        let l = d.default_layer();
        let mut ids = vec![];
        for (k, kind) in ["Mandala", "Gear", "Sprocket", "Flange", "Flange", "Bracket", "Bracket", "Gusset", "Gusset", "Gusset"].iter().enumerate() {
            let p = crate::generators::defaults(kind);
            for c in crate::generators::generate(kind, &p, v2(k as f64 * 400.0, 0.0)) {
                ids.push(d.add_entity(l, vec![c], None));
            }
        }
        crate::nest::nest_sheets(&mut d, &ids, 1.5, &crate::nest::NestOpts::default(), 1);
        d.operations.push(crate::cam::Operation::default());
        let m = crate::library::builtin_machines().remove(0);
        let post = crate::post::builtin_posts().into_iter().find(|p| p.name.contains("FireControl")).unwrap();
        let time = |name: &str, n: usize, f: &mut dyn FnMut()| {
            let t = Instant::now();
            for _ in 0..n {
                f();
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
            eprintln!("{name:40} {ms:8.3} ms");
            ms
        };
        let mut tp = crate::cam::generate(&d);
        eprintln!("job: {} cuts", tp.cuts.len());
        time("cam::generate (toolpath)", 10, &mut || tp = crate::cam::generate(&d));
        let mut g = String::new();
        time("post.run (G-code text)", 10, &mut || g = post.run(&crate::post::PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap());
        eprintln!("program: {} lines", g.lines().count());
        let mut tr = Track::default();
        time("sim::simulate", 10, &mut || tr = simulate(&g, &TwinParams::default()));
        eprintln!("steps: {}", tr.steps.len());
        time("track.burnt(total)  (planned paths)", 10, &mut || {
            std::hint::black_box(tr.burnt(tr.total));
        });
        time("track.burnt(t/2)    (burnt so far)", 10, &mut || {
            std::hint::black_box(tr.burnt(tr.total / 2.0));
        });
        time("track.pose(t)", 1000, &mut || {
            std::hint::black_box(tr.pose(tr.total / 3.0));
        });
        let d2 = d.clone();
        time("doc == doc (change check)", 100, &mut || {
            std::hint::black_box(d2 == d);
        });
    }
}
