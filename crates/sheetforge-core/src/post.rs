//! Post-processors: editable text templates (TOML) that turn a [`Toolpath`] into G-code.
//!
//! A template has one field per event (header, rapid, pierce, line, arc, cut end, footer).
//! Inside a field:
//! * `{name}` inserts a value (numbers are formatted with the post's decimals),
//! * `{?flag}…{/flag}` keeps the text only when `flag` is true / non-zero,
//! * `{!flag}…{/flag}` keeps it only when `flag` is false / zero,
//! * `{F}` inserts ` F<feed>` only when the feed changed (modal feed).
//!
//! Lines that end up empty are dropped. Users can drop their own `*.toml` posts into the
//! posts folder to drive any table.

use crate::cam::{Move, Toolpath};
use crate::doc::{Document, Units};
use crate::geom::{Seg, V2};
use crate::library::Machine;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_ext")]
    pub extension: String,
    #[serde(default = "default_decimals")]
    pub decimals: usize,
    /// Output G2/G3 arcs. When false arcs are broken into short lines.
    #[serde(default = "yes")]
    pub arcs: bool,
    /// Largest arc sweep in one move, degrees (FireControl wants full circles split).
    #[serde(default = "default_sweep")]
    pub max_arc_sweep: f64,
    #[serde(default)]
    pub line_numbers: bool,
    /// The controller probes and moves the torch up and down by itself (QtPlasmaC and Lincoln's
    /// Accumove do, from their own settings), so the program has no Z moves. Only the simulation needs to know.
    #[serde(default)]
    pub controller_z: bool,
    /// Always write a decimal point ("5.0" not "5"), like Langmuir's own posts.
    #[serde(default)]
    pub force_decimal: bool,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub op_start: String,
    #[serde(default)]
    pub rapid: String,
    #[serde(default)]
    pub pierce: String,
    #[serde(default)]
    pub line: String,
    #[serde(default)]
    pub arc_cw: String,
    #[serde(default)]
    pub arc_ccw: String,
    #[serde(default)]
    pub cut_end: String,
    /// Torch off before a tab gap (no retract). Empty = use cut_end.
    #[serde(default)]
    pub cut_pause: String,
    /// Torch back on after a tab gap. Empty (all built-in posts) = a full pierce: the restart point
    /// is solid metal past the tab, so it needs pierce height and the pierce delay like any pierce.
    /// Only fill this in for a controller that handles that itself.
    #[serde(default)]
    pub restart: String,
    /// Mid-cut torch height control off / on (corner lock). Empty = not supported.
    #[serde(default)]
    pub thc_lock: String,
    #[serde(default)]
    pub thc_unlock: String,
    /// Wait for the operator to press start again (`M0`). Empty = programs for this table can't.
    #[serde(default)]
    pub stop: String,
    #[serde(default)]
    pub footer: String,
    #[serde(default = "default_comment")]
    pub comment: String,
}

fn default_ext() -> String {
    "nc".into()
}
fn default_decimals() -> usize {
    4
}
fn yes() -> bool {
    true
}
fn default_sweep() -> f64 {
    180.0
}
fn default_comment() -> String {
    "({text})".into()
}

#[derive(Clone, Debug)]
pub enum Val {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl Val {
    fn truthy(&self) -> bool {
        match self {
            Val::Num(n) => n.abs() > 1e-12,
            Val::Str(s) => !s.is_empty(),
            Val::Bool(b) => *b,
        }
    }
}

pub fn fmt_num(v: f64, decimals: usize) -> String {
    let mut s = format!("{:.*}", decimals, v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// Like [`fmt_num`] but keeps at least one decimal ("5.0").
pub fn fmt_num_dec(v: f64, decimals: usize) -> String {
    let s = fmt_num(v, decimals);
    if s.contains('.') || decimals == 0 { s } else { format!("{s}.0") }
}

/// Expand a template with variables.
pub fn expand(tpl: &str, vars: &HashMap<&str, Val>, decimals: usize) -> String {
    expand_opt(tpl, vars, decimals, false)
}

pub fn expand_opt(tpl: &str, vars: &HashMap<&str, Val>, decimals: usize, force_decimal: bool) -> String {
    // Conditionals first.
    let mut s = tpl.to_string();
    // The first of either.
    while let Some(start) = [s.find("{?"), s.find("{!")].into_iter().flatten().min() {
        let negate = &s[start + 1..start + 2] == "!";
        let Some(close) = s[start..].find('}') else { break };
        let name = s[start + 2..start + close].to_string();
        let end_tag = format!("{{/{name}}}");
        let body_start = start + close + 1;
        let Some(end_rel) = s[body_start..].find(&end_tag) else {
            s.replace_range(start..body_start, "");
            continue;
        };
        let body = s[body_start..body_start + end_rel].to_string();
        let keep = vars.get(name.as_str()).map(|v| v.truthy()).unwrap_or(false) != negate;
        s.replace_range(start..body_start + end_rel + end_tag.len(), if keep { &body } else { "" });
    }
    // Placeholders.
    let mut out = String::with_capacity(s.len());
    let mut rest = s.as_str();
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) => {
                let name = &after[..j];
                match vars.get(name) {
                    Some(Val::Num(n)) => out.push_str(&if force_decimal { fmt_num_dec(*n, decimals) } else { fmt_num(*n, decimals) }),
                    // Text from the drawing (names, file names, material…) never adds a line:
                    // a newline in a name would otherwise become a G-code block that moves
                    // the machine.
                    Some(Val::Str(t)) => out.extend(t.chars().filter(|c| !c.is_control())),
                    Some(Val::Bool(b)) => out.push_str(if *b { "1" } else { "0" }),
                    None => {}
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub struct PostInput<'a> {
    pub doc: &'a Document,
    pub toolpath: &'a Toolpath,
    pub machine: &'a Machine,
    pub filename: &'a str,
}

struct Emitter {
    lines: Vec<String>,
    line_numbers: bool,
    n: usize,
}

impl Emitter {
    fn push_block(&mut self, text: &str) {
        for l in text.lines() {
            let l = l.trim_end();
            if l.trim().is_empty() {
                continue;
            }
            if self.line_numbers && !l.starts_with(['(', '%', '\'']) {
                self.n += 10;
                self.lines.push(format!("N{} {}", self.n, l));
            } else {
                self.lines.push(l.to_string());
            }
        }
    }
}

impl Post {
    pub fn from_toml(s: &str) -> Result<Post, String> {
        toml::from_str(s).map_err(|e| e.to_string())
    }
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// What's wrong with the templates, in words: a value that doesn't exist (or isn't known
    /// yet at that point), a `{?flag}` with no `{/flag}`. A misspelt name used to post as
    /// nothing at all, `G0 Z` with no height, so a post with any of these never runs.
    pub fn problems(&self) -> Vec<String> {
        const JOB: &str = "units_code units_name inch filename app_version date machine safe_z has_z probe_fast_dist probe_fast_feed probe_slow_dist probe_slow_feed switch_offset blend_tol material thickness program_speed comment_filename job_comment";
        const CUT: &str = "op_name op_comment tool_name amps cut_index kerf pierce_height cut_height pierce_delay pierce_delay_ms edge_start mark end_delay end_delay_ms plunge_rate feed heights ihs plunge thc small_hole";
        let cut = [CUT, "x y"].join(" ");
        let line = [&cut, "F"].join(" ");
        let arc = [&line, "i j cx cy r"].join(" ");
        let mut out = vec![];
        for (field, tpl, more) in [
            ("header", &self.header, ""),
            ("op_start", &self.op_start, CUT),
            ("rapid", &self.rapid, cut.as_str()),
            ("pierce", &self.pierce, &cut),
            ("restart", &self.restart, &cut),
            ("line", &self.line, &line),
            ("arc_cw", &self.arc_cw, &arc),
            ("arc_ccw", &self.arc_ccw, &arc),
            ("thc_lock", &self.thc_lock, &cut),
            ("thc_unlock", &self.thc_unlock, &cut),
            ("cut_end", &self.cut_end, &cut),
            ("cut_pause", &self.cut_pause, &cut),
            ("stop", &self.stop, CUT),
            ("footer", &self.footer, ""),
        ] {
            let known = |n: &str| JOB.split(' ').chain(more.split(' ')).any(|k| !k.is_empty() && k == n);
            check_template(field, tpl, known, &mut out);
        }
        check_template("comment", &self.comment, |n| n == "text", &mut out);
        for (field, tpl, need) in [("line", &self.line, "x y"), ("arc_cw", &self.arc_cw, "x y"), ("arc_ccw", &self.arc_ccw, "x y"), ("rapid", &self.rapid, "x y")] {
            if (self.arcs || !field.starts_with("arc")) && !need.split(' ').all(|n| tpl.contains(&format!("{{{n}}}"))) {
                out.push(format!("{field}: has no {{x}} and {{y}}, so the machine wouldn't go anywhere"));
            }
        }
        out
    }

    /// The program for a toolpath, or why there can't be one.
    pub fn run(&self, input: &PostInput) -> Result<String, String> {
        let wrong = self.problems();
        if !wrong.is_empty() {
            return Err(format!("the post \"{}\" has mistakes in it, so no G-code was made: {}", self.name, wrong.join(" · ")));
        }
        let units = input.machine.units;
        let sc = 1.0 / units.scale();
        // Inch programs need 4 decimals: at 3, arc centres can be off by 0.0005" and controllers
        // like GRBL reject the arc (error 33) in the middle of a cut.
        let d = if units == Units::Inch { self.decimals.max(4) } else { self.decimals };
        let m = input.machine;
        let mut em = Emitter { lines: vec![], line_numbers: self.line_numbers, n: 0 };
        let fd = self.force_decimal;
        let expand = |t: &str, v: &HashMap<&str, Val>, d: usize| expand_opt(t, v, d, fd);

        let mut base: HashMap<&str, Val> = HashMap::new();
        base.insert("units_code", Val::Str(if units == Units::Inch { "G20".into() } else { "G21".into() }));
        base.insert("units_name", Val::Str(if units == Units::Inch { "Inches".into() } else { "Metric".into() }));
        base.insert("inch", Val::Bool(units == Units::Inch));
        base.insert("filename", Val::Str(input.filename.into()));
        base.insert("app_version", Val::Str(env!("CARGO_PKG_VERSION").into()));
        base.insert("date", Val::Str(crate::util::now_string()));
        base.insert("machine", Val::Str(m.name.clone()));
        base.insert("safe_z", Val::Num(m.safe_z * sc));
        base.insert("has_z", Val::Bool(m.has_z));
        base.insert("probe_fast_dist", Val::Num(-m.probe_fast_dist.abs() * sc));
        base.insert("probe_fast_feed", Val::Num(m.probe_fast_feed * sc));
        base.insert("probe_slow_dist", Val::Num(m.probe_slow_dist * sc));
        base.insert("probe_slow_feed", Val::Num(m.probe_slow_feed * sc));
        base.insert("switch_offset", Val::Num(m.switch_offset * sc));
        // Path blending tolerance (LinuxCNC G64 P): 0.1 mm in the program's units.
        base.insert("blend_tol", Val::Num(0.1 * sc));
        base.insert("material", Val::Str(input.doc.sheet.material.clone()));
        base.insert("thickness", Val::Num(input.doc.sheet.thickness * sc));
        let max_feed = input.toolpath.cuts.iter().map(|c| c.feed).fold(0.0, f64::max) * sc;
        base.insert("program_speed", Val::Num(max_feed.round()));
        let comment = |t: &str| -> String {
            // Nothing that could end the comment early or start a new block: brackets become
            // [ ], comment/program characters and control characters (newlines) are dropped.
            // Plain ASCII only: some controllers choke on anything else in a comment.
            let safe: String = t
                .chars()
                .filter(|c| !c.is_control() && !matches!(c, ';' | '%'))
                .map(|c| match c {
                    '(' => '[',
                    ')' => ']',
                    '·' | '–' | '—' => '-',
                    '×' => 'x',
                    '″' | '“' | '”' => '"',
                    c if c.is_ascii() => c,
                    _ => '?',
                })
                .collect();
            self.comment.replace("{text}", &safe)
        };
        base.insert("comment_filename", Val::Str(comment(input.filename)));
        // What the program is for, so the right file goes on the right sheet.
        let doc = input.doc;
        let thick = crate::library::thickness_name(&doc.sheet.material, doc.sheet.thickness).unwrap_or_else(|| format!("{} {}", units.fmt(doc.sheet.thickness), units.suffix()));
        base.insert("job_comment", Val::Str(comment(&format!("{} {} - {}", doc.sheet.material, thick, crate::util::now_string()))));

        em.push_block(&expand(&self.header, &base, d));

        let mut last_op: Option<usize> = None;
        let mut last_feed: Option<f64>;
        let mut pos = V2 { x: f64::NAN, y: f64::NAN };
        for (ci, cut) in input.toolpath.cuts.iter().enumerate() {
            let Some(op) = input.doc.operations.get(cut.op) else { continue };
            // Never post a coordinate that isn't a real number (NaN/infinity from broken input).
            let finite = |q: V2| q.x.is_finite() && q.y.is_finite();
            if !finite(cut.pierce)
                || cut.moves.iter().any(|m| match *m {
                    Move::Line { to } => !finite(to),
                    Move::Arc { to, c, .. } => !finite(to) || !finite(c),
                })
                || !cut.feed.is_finite()
                || (cut.feed <= 0.0 && !cut.mark)
            {
                return Err(format!("cut {} (operation \"{}\") has no usable position or a feed of 0, so no G-code was made", ci + 1, op.name));
            }
            let t = &op.tool;
            let mut v = base.clone();
            v.insert("op_name", Val::Str(op.name.clone()));
            // The cutter's amps are set by hand on the machine: say what they should be.
            v.insert("op_comment", Val::Str(comment(&format!("{} - {} - set cutter to {:.0} A", op.name, t.name, t.amps))));
            v.insert("tool_name", Val::Str(t.name.clone()));
            v.insert("amps", Val::Num(t.amps));
            v.insert("cut_index", Val::Num((ci + 1) as f64));
            v.insert("kerf", Val::Num(t.kerf * sc));
            // A drill mark can fire closer than a pierce for a sharper dimple.
            let ph = if cut.mark && op.mark.height > 0.0 { op.mark.height } else { t.pierce_height };
            v.insert("pierce_height", Val::Num(ph * sc));
            v.insert("cut_height", Val::Num(t.cut_height * sc));
            // A common-line piece starts in an existing kerf: nothing to pierce.
            let delay = if cut.mark { op.mark.delay } else if cut.edge_start { 0.0 } else { t.pierce_delay };
            v.insert("pierce_delay", Val::Num(delay));
            v.insert("edge_start", Val::Bool(cut.edge_start));
            v.insert("mark", Val::Bool(cut.mark));
            v.insert("pierce_delay_ms", Val::Num((delay * 1000.0).round()));
            v.insert("end_delay", Val::Num(t.end_delay));
            v.insert("end_delay_ms", Val::Num((t.end_delay * 1000.0).round()));
            v.insert("plunge_rate", Val::Num(t.plunge_rate * sc));
            v.insert("feed", Val::Num(cut.feed * sc));
            // A machine without a powered Z can't probe or change height, and one without THC
            // must never get THC commands, whatever the tool's cut chart says.
            // `heights`: the torch goes to pierce and cut height (Z machine, heights set);
            // `ihs`: it finds the plate first by touching off. With IHS off the heights are
            // still used, from the Z zero you set by hand, never firing up at safe Z.
            let heights = m.has_z && t.pierce_height > 0.0 && t.cut_height > 0.0;
            let ihs = heights && t.ihs;
            let thc = m.has_thc && cut.thc && !cut.mark;
            v.insert("has_z", Val::Bool(m.has_z));
            v.insert("heights", Val::Bool(heights));
            v.insert("ihs", Val::Bool(ihs));
            // Drop to cut height after the pierce: not for a drill mark (the torch is still lit
            // and about to go out; lowering it would only widen the mark).
            v.insert("plunge", Val::Bool(heights && !cut.mark));
            v.insert("thc", Val::Bool(thc));
            v.insert("small_hole", Val::Bool(cut.small_hole));

            if last_op != Some(cut.op) {
                em.push_block(&expand(&self.op_start, &v, d));
                last_op = Some(cut.op);
                if !op.stop_first.is_empty() {
                    if self.stop.trim().is_empty() {
                        return Err(format!("\"{}\" needs the program to stop before it, and the post \"{}\" has no command for that", op.name, self.name));
                    }
                    em.push_block(&comment(&format!("STOP: {}", op.stop_first)));
                    em.push_block(&expand(&self.stop, &v, d));
                }
            }
            v.insert("x", Val::Num(cut.pierce.x * sc));
            v.insert("y", Val::Num(cut.pierce.y * sc));
            if !pos.near(cut.pierce, 1e-6) {
                em.push_block(&expand(&self.rapid, &v, d));
            }
            if cut.mark {
                em.push_block(&expand(&self.comment, &{
                    let mut c = v.clone();
                    c.insert("text", Val::Str("drill mark".into()));
                    c
                }, d));
            }
            if cut.restart && !self.restart.is_empty() {
                em.push_block(&expand(&self.restart, &v, d));
            } else {
                em.push_block(&expand(&self.pierce, &v, d));
            }
            last_feed = None; // pierce block may have set its own feed (plunge)
            let feed_out = cut.feed * sc;
            let mut p = cut.pierce;
            let lockable = thc && !self.thc_lock.is_empty();
            for (mi, mv) in cut.moves.iter().enumerate() {
                if lockable {
                    if cut.thc_lock.iter().any(|r| r.0 == mi) {
                        em.push_block(&expand(&self.thc_lock, &v, d));
                    } else if cut.thc_lock.iter().any(|r| r.1 == mi) && !self.thc_unlock.is_empty() {
                        em.push_block(&expand(&self.thc_unlock, &v, d));
                    }
                }
                let pieces = self.split_move(p, mv);
                for piece in pieces {
                    let fstr = if last_feed.is_none_or(|f| (f - feed_out).abs() > 1e-9) {
                        last_feed = Some(feed_out);
                        format!(" F{}", if fd { fmt_num_dec(feed_out, d.min(2)) } else { fmt_num(feed_out, d.min(2)) })
                    } else {
                        String::new()
                    };
                    let had_feed = !fstr.is_empty();
                    v.insert("F", Val::Str(fstr));
                    match piece {
                        Move::Line { to } => {
                            v.insert("x", Val::Num(to.x * sc));
                            v.insert("y", Val::Num(to.y * sc));
                            em.push_block(&expand(&self.line, &v, d));
                            p = to;
                        }
                        Move::Arc { to, c, ccw } => {
                            // An arc whose end rounds to (nearly) its start would be read by the
                            // controller as a whole circle and gouge the part. Unless it really
                            // goes most of the way round, write it as a straight move.
                            let unit = 10f64.powi(d.min(9) as i32);
                            let q = |x: f64| (x * sc * unit).round();
                            let steps = (q(to.x) - q(p.x)).abs() + (q(to.y) - q(p.y)).abs();
                            let big = matches!(piece.seg(p), Seg::Arc { sweep, .. } if sweep.abs() > std::f64::consts::PI);
                            if steps <= 2.0 && !big {
                                if steps > 0.0 {
                                    v.insert("x", Val::Num(to.x * sc));
                                    v.insert("y", Val::Num(to.y * sc));
                                    em.push_block(&expand(&self.line, &v, d));
                                } else if had_feed {
                                    // Nothing written: the feed still has to go out on the next move.
                                    last_feed = None;
                                }
                                p = to;
                                continue;
                            }
                            v.insert("x", Val::Num(to.x * sc));
                            v.insert("y", Val::Num(to.y * sc));
                            // I/J from the positions as written (rounded), so the controller's
                            // centre matches the radius to both ends.
                            let rd = |x: f64| {
                                let k = 10f64.powi(d as i32);
                                (x * k).round() / k
                            };
                            v.insert("i", Val::Num(rd(c.x * sc) - rd(p.x * sc)));
                            v.insert("j", Val::Num(rd(c.y * sc) - rd(p.y * sc)));
                            v.insert("cx", Val::Num(c.x * sc));
                            v.insert("cy", Val::Num(c.y * sc));
                            v.insert("r", Val::Num((p - c).len() * sc));
                            em.push_block(&expand(if ccw { &self.arc_ccw } else { &self.arc_cw }, &v, d));
                            p = to;
                        }
                    }
                }
            }
            pos = p;
            // A lock that runs to the very end of the cut: switch THC back on (the next cut
            // expects it on; some controllers keep the lock until told otherwise).
            if lockable && !self.thc_unlock.is_empty() && cut.thc_lock.iter().any(|r| r.1 >= cut.moves.len()) {
                em.push_block(&expand(&self.thc_unlock, &v, d));
            }
            if cut.pause_after && !self.cut_pause.is_empty() {
                em.push_block(&expand(&self.cut_pause, &v, d));
            } else {
                em.push_block(&expand(&self.cut_end, &v, d));
            }
        }
        em.push_block(&expand(&self.footer, &base, d));
        let mut s = em.lines.join("\n");
        s.push('\n');
        Ok(s)
    }

    /// Split a move into postable pieces: arcs too large get halved, and with `arcs = false`
    /// arcs become line segments. Degenerate arcs become lines.
    fn split_move(&self, from: V2, mv: &Move) -> Vec<Move> {
        match *mv {
            Move::Line { .. } => vec![*mv],
            Move::Arc { to, c, ccw } => {
                let seg = mv.seg(from);
                let Seg::Arc { r, start, sweep, .. } = seg else { return vec![*mv] };
                if r < 1e-4 {
                    return vec![Move::Line { to }];
                }
                if !self.arcs {
                    let mut pts = vec![];
                    seg.flatten_into(0.01, &mut pts);
                    return pts.into_iter().map(|p| Move::Line { to: p }).collect();
                }
                let max = if self.max_arc_sweep > 1.0 { self.max_arc_sweep.to_radians() } else { std::f64::consts::TAU };
                let n = ((sweep.abs() - 1e-9) / max).ceil().max(1.0) as usize;
                if n == 1 {
                    return vec![*mv];
                }
                (1..=n)
                    .map(|k| {
                        let p = if k == n { to } else { c + V2::from_angle(start + sweep * k as f64 / n as f64) * r };
                        Move::Arc { to: p, c, ccw }
                    })
                    .collect()
            }
        }
    }
}

/// Check one template's `{…}` tags.
fn check_template(field: &str, tpl: &str, known: impl Fn(&str) -> bool, out: &mut Vec<String>) {
    let mut open: Vec<&str> = vec![];
    let mut rest = tpl;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else {
            out.push(format!("{field}: a {{ with no }}"));
            return;
        };
        let tag = &rest[i + 1..i + j];
        rest = &rest[i + j + 1..];
        let name = tag.trim_start_matches(['?', '!', '/']);
        if !known(name) {
            out.push(format!("{field}: there is no value called {{{name}}} here"));
        } else if tag.starts_with(['?', '!']) {
            open.push(name);
        } else if tag.starts_with('/') {
            match open.iter().rposition(|o| *o == name) {
                Some(k) => {
                    open.remove(k);
                }
                None => out.push(format!("{field}: {{/{name}}} ends something that never began")),
            }
        }
    }
    out.extend(open.iter().map(|n| format!("{field}: {{?{n}}} has no {{/{n}}}")));
}

/// Turn a program into a dry run: the torch never fires and THC is never enabled (with no arc,
/// THC sees 0 V and would drive the torch into the plate). Probing and motion are kept.
/// `comment` is the post's own way to write one.
pub fn dry_run(gcode: &str, comment: &str) -> String {
    let note = |t: &str| comment.replace("{text}", t);
    let head = note("DRY RUN - torch disabled");
    let mut out = String::with_capacity(gcode.len() + 64);
    for (i, line) in gcode.lines().enumerate() {
        let t = line.trim();
        // FireControl's version line has to stay first.
        let version = i == 0 && t.starts_with("(v");
        if i == 0 && !version {
            out.push_str(&head);
            out.push('\n');
        }
        let words = crate::gcode::words(t);
        if crate::gcode::fires(&words) || words.contains(&('H', 1.0)) {
            // Comments can't nest: the line's own comment brackets become [ ].
            out.push_str(&note(&format!("dry run: {}", t.replace('(', "[").replace(')', "]"))));
        } else {
            out.push_str(line);
        }
        out.push('\n');
        if version {
            out.push_str(&head);
            out.push('\n');
        }
    }
    out
}

pub fn builtin_posts() -> Vec<Post> {
    [FIRECONTROL, TORCHMATE, LINUXCNC_PLASMAC, GRBL, GENERIC_Z]
        .iter()
        .filter_map(|s| Post::from_toml(s).map_err(|e| eprintln!("builtin post error: {e}")).ok())
        .collect()
}

pub const FIRECONTROL: &str = r#"
name = "Langmuir FireControl"
description = "Langmuir Systems CrossFire / CrossFire PRO / XR running FireControl. IHS probe, LS-THC (H0/H1), PS speed comment. Follows Langmuir's 'Post Processing for FireControl' guide v1.0."
extension = "nc"
decimals = 4
arcs = true
max_arc_sweep = 180
force_decimal = true
header = """
(v1.6-sc)
(SheetForge {app_version})
{comment_filename}
{job_comment}
G90 G94
G17
{units_code} (Units: {units_name})
H0
"""
op_start = "{op_comment}"
rapid = "G0 X{x} Y{y}"
pierce = """
{?ihs}G92 Z0.
G38.2 Z{probe_fast_dist} F{probe_fast_feed}
G38.4 Z{probe_slow_dist} F{probe_slow_feed}
G92 Z0.
G0 Z{switch_offset}
G92 Z0.
G0 Z{pierce_height}{/ihs}{?heights}{!ihs}G0 Z{pierce_height}{/ihs}{/heights}
M3
{?pierce_delay}G4 P{pierce_delay}{/pierce_delay}
{?plunge}G1 Z{cut_height} F{plunge_rate}{/plunge}
{?thc}H1{/thc}
"""
line = "G1 X{x} Y{y}{F}"
arc_cw = "G2 X{x} Y{y} I{i} J{j}{F}"
arc_ccw = "G3 X{x} Y{y} I{i} J{j}{F}"
cut_end = """
H0
M5
{?end_delay}G4 P{end_delay}{/end_delay}
{?heights}G0 Z{safe_z}{/heights}
"""
cut_pause = """
H0
M5
"""
thc_lock = "H0"
thc_unlock = "H1"
footer = """
M5
M30
(PS{program_speed})
"""
"#;

/// From appendix A of Lincoln's Torchmate VMD manual. Things to keep: `G20` there scales the
/// whole program (inches are `G70`), comments start with a `'`, `M64`/`M65` are the torch, and
/// the last line has to be `M02`. Newer versions want a G or M word on every line. The manual
/// doesn't say what a full circle does, so there are none.
pub const TORCHMATE: &str = r#"
name = "Lincoln Torchmate (Accumove)"
description = "Lincoln Electric Torchmate 4400 / 4800 and other tables run by the Accumove controller and VMD software. The controller finds the plate, sets the heights, waits for the pierce and holds the arc voltage from its own screen; the program only moves the torch and fires it (M64/M65). Written from Lincoln's VMD manual; not tried on a machine yet."
extension = "gm"
decimals = 4
max_arc_sweep = 180
controller_z = true
comment = "'{text}"
header = """
{comment_filename}
'SheetForge {app_version}
{job_comment}
'Kerf is already in this program: answer Yes to Is Kerf Compensated
{?inch}G70{/inch}{!inch}G71{/inch}
G90
M06 T1
"""
op_start = """
{op_comment}
{?heights}'Check on the screen: pierce height {pierce_height}, cut height {cut_height}, pierce delay {pierce_delay} s{/heights}
"""
rapid = "G00 X{x} Y{y}"
pierce = "M64"
line = "G01 X{x} Y{y}{F}"
arc_cw = "G02 X{x} Y{y} I{i} J{j}{F}"
arc_ccw = "G03 X{x} Y{y} I{i} J{j}{F}"
cut_end = """
M65
{?end_delay_ms}G04 D{end_delay_ms}{/end_delay_ms}
"""
cut_pause = "M65"
stop = "M00"
footer = "M02"
"#;

pub const LINUXCNC_PLASMAC: &str = r#"
name = "LinuxCNC QtPlasmaC"
description = "LinuxCNC with QtPlasmaC. QtPlasmaC does probing and THC itself from its material table, so this post only fires the torch. Check against your config before cutting."
extension = "ngc"
decimals = 4
controller_z = true
header = """
{comment_filename}
{job_comment}
{units_code} G40 G49 G80 G90 G92.1 G94 G97
G64 P{blend_tol}
"""
op_start = "{op_comment}"
rapid = "G0 X{x} Y{y}"
pierce = """
{?mark}M3 $2 S1 (spotting){/mark}{!mark}M3 $0 S1{/mark}
{!mark}{!thc}M62 P2 (THC off: small hole){/thc}{/mark}
"""
line = "G1 X{x} Y{y}{F}"
arc_cw = "G2 X{x} Y{y} I{i} J{j}{F}"
arc_ccw = "G3 X{x} Y{y} I{i} J{j}{F}"
cut_end = """
{?mark}M5 $2{/mark}{!mark}M5 $0{/mark}
{!mark}{!thc}M63 P2 (THC on){/thc}{/mark}
"""
cut_pause = "M5 $0"
thc_lock = "M62 P2 (THC off)"
thc_unlock = "M63 P2 (THC on)"
stop = "M0"
footer = """
G0 X0 Y0
M2
"""
"#;

pub const GRBL: &str = r#"
name = "GRBL (no Z, M3/M5 torch)"
description = "GRBL / grblHAL / FluidNC tables with no Z axis: M3 fires the torch through the spindle/laser output, dwell for pierce."
extension = "nc"
decimals = 3
header = """
{comment_filename}
{job_comment}
{units_code}
G90 G94 G17
M5
"""
op_start = "{op_comment}"
rapid = "G0 X{x} Y{y}"
pierce = """
M3 S1000
{?pierce_delay}G4 P{pierce_delay}{/pierce_delay}
"""
line = "G1 X{x} Y{y}{F}"
arc_cw = "G2 X{x} Y{y} I{i} J{j}{F}"
arc_ccw = "G3 X{x} Y{y} I{i} J{j}{F}"
cut_end = """
M5
{?end_delay}G4 P{end_delay}{/end_delay}
"""
cut_pause = "M5"
footer = """
M5
G0 X0 Y0
M30
"""
"#;

pub const GENERIC_Z: &str = r#"
name = "Generic plasma (Z + G31 probe)"
description = "Starting point for a home-built table on Mach3/Mach4/LinuxCNC-style controllers with a floating-head probe on G31. Edit to suit."
extension = "tap"
decimals = 4
header = """
{comment_filename}
{job_comment}
{units_code}
G90 G94 G17 G40 G49
"""
op_start = "{op_comment}"
rapid = """
{?has_z}G0 Z{safe_z}{/has_z}
G0 X{x} Y{y}
"""
pierce = """
{?ihs}G31 Z{probe_fast_dist} F{probe_slow_feed}
G92 Z0
G0 Z{switch_offset}
G92 Z0
G0 Z{pierce_height}{/ihs}{?heights}{!ihs}G0 Z{pierce_height}{/ihs}{/heights}
M3
{?pierce_delay}G4 P{pierce_delay}{/pierce_delay}
{?plunge}G1 Z{cut_height} F{plunge_rate}{/plunge}
"""
line = "G1 X{x} Y{y}{F}"
arc_cw = "G2 X{x} Y{y} I{i} J{j}{F}"
arc_ccw = "G3 X{x} Y{y} I{i} J{j}{F}"
cut_end = """
M5
{?end_delay}G4 P{end_delay}{/end_delay}
{?has_z}G0 Z{safe_z}{/has_z}
"""
cut_pause = "M5"
footer = """
{?has_z}G0 Z{safe_z}{/has_z}
G0 X0 Y0
M30
"""
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::{Operation, generate};

    #[test]
    fn heights_without_touch_off_and_qtplasmac_small_holes() {
        // A Z machine with IHS turned off still pierces at pierce height and retracts; it never
        // fires up at safe Z.
        let mut d = crate::doc::Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![crate::geom::Contour::rect(crate::geom::v2(10.0, 10.0), crate::geom::v2(110.0, 60.0)), crate::geom::Contour::circle(crate::geom::v2(30.0, 30.0), 3.0)], None);
        let mut op = Operation::default();
        op.tool.ihs = false;
        d.operations.push(op);
        let tp = generate(&d);
        let machines = crate::library::builtin_machines();
        for (post_src, mname) in [(FIRECONTROL, "Langmuir CrossFire PRO 4x3 (THC)"), (GENERIC_Z, "")] {
            let post = Post::from_toml(post_src).unwrap();
            let mut m = machines.iter().find(|m| m.name == mname).or(machines.iter().find(|m| m.has_z)).unwrap().clone();
            m.has_z = true;
            let g = post.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
            let lines: Vec<&str> = g.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                if l.trim() == "M3" {
                    let before: Vec<&&str> = lines[..i].iter().rev().take_while(|l| !l.starts_with("G0 X") && !l.starts_with("G1 X") && !l.starts_with("G2") && !l.starts_with("G3")).collect();
                    assert!(before.iter().any(|l| l.starts_with("G0 Z0.15") || l.starts_with("G0 Z3.81") || l.starts_with("G0 Z0.1500")), "{}: no pierce height before M3:\n{g}", post.name);
                    assert!(!before.iter().any(|l| l.starts_with("G38") || l.starts_with("G31")), "{}: probed with IHS off", post.name);
                }
            }
            assert!(lines.iter().filter(|l| l.starts_with("G0 Z")).count() >= 4, "{}: no retracts:\n{g}", post.name);
        }
        // QtPlasmaC: a small hole (THC off in its group) turns THC off and back on.
        let mut d2 = d.clone();
        d2.operations[0].tool.ihs = true;
        let tp = generate(&d2);
        let post = Post::from_toml(LINUXCNC_PLASMAC).unwrap();
        let m = machines.iter().find(|m| m.has_thc).unwrap();
        let g = post.run(&PostInput { doc: &d2, toolpath: &tp, machine: m, filename: "t" }).unwrap();
        if tp.cuts.iter().any(|c| !c.thc) {
            assert!(g.contains("M62 P2") && g.contains("M63 P2"), "{g}");
        }
    }
    use crate::geom::{Contour, Seg, V2, v2};

    #[test]
    fn mistakes_in_a_post_are_found_and_the_built_in_ones_have_none() {
        for p in builtin_posts() {
            assert_eq!(p.problems(), Vec::<String>::new(), "{}", p.name);
        }
        let mut p = builtin_posts().remove(0);
        p.pierce = "G0 Z{peirce_height}\nG0 X{x} I{i}\n{?thc}H1".into();
        p.header = "X{x} {/thc".into();
        let w = p.problems().join("\n");
        for want in ["{peirce_height}", "pierce: there is no value called {i}", "{?thc} has no {/thc}", "header: there is no value called {x}", "a { with no }"] {
            assert!(w.contains(want), "{want} not in:\n{w}");
        }
    }

    #[test]
    fn dry_run_strips_torch_and_thc() {
        let g = "(v1.6-sc)\nG90\nM3\nG4 P0.2\nH1\nG1 X1 F100\nH0\nM5\nM30\n(PS100)\n";
        assert_eq!(dry_run("M3 S1 G4 P0.2 M5\n", "({text})").lines().nth(1), Some("(dry run: M3 S1 G4 P0.2 M5)"));
        let d = dry_run(g, "({text})");
        assert!(d.starts_with("(v1.6-sc)\n(DRY RUN"));
        assert!(!d.lines().any(|l| l.trim() == "M3" || l.trim() == "H1"));
        assert!(d.contains("G1 X1 F100") && d.trim_end().ends_with("(PS100)"));
    }

    #[test]
    fn template_conditionals() {
        let mut v: HashMap<&str, Val> = HashMap::new();
        v.insert("a", Val::Bool(true));
        v.insert("b", Val::Num(0.0));
        v.insert("x", Val::Num(1.23456));
        let s = expand("{?a}A{/a}{?b}B{/b}{!b}nb{/b} X{x}", &v, 4);
        assert_eq!(s, "Anb X1.2346");
    }

    #[test]
    fn firecontrol_output_shape() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))], None);
        d.add_entity(l, vec![Contour::circle(v2(50.0, 25.0), 10.0)], None);
        d.operations.push(Operation::default());
        let tp = generate(&d);
        let posts = builtin_posts();
        assert_eq!(posts.len(), 5);
        let fc = &posts[0];
        let m = crate::library::builtin_machines().remove(0);
        let g = fc.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "test" }).unwrap();
        let lines: Vec<&str> = g.lines().collect();
        assert_eq!(lines[0], "(v1.6-sc)");
        assert!(lines.last().unwrap().starts_with("(PS"));
        assert!(g.contains("G38.2 Z-5.0 F100.0"), "{g}");
        assert!(g.contains("\nH1\n"));
        assert!(g.contains("G20"));
        // Max 4 decimals everywhere.
        for l in &lines {
            for w in l.split_whitespace() {
                if let Some(dot) = w.find('.') {
                    let digits = w[dot + 1..].chars().take_while(|c| c.is_ascii_digit()).count();
                    assert!(digits <= 4, "{w}");
                }
            }
        }
        // No full-circle arcs: every G2/G3 has start != end.
        assert_eq!(g.matches("\nM3\n").count(), 2);
    }

    /// Everything in a Torchmate program is in the list of codes in Lincoln's manual.
    #[test]
    fn torchmate_programs_use_only_what_the_accumove_knows() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(20.0, 20.0), v2(220.0, 120.0)), Contour::circle(v2(120.0, 70.0), 20.0)], None);
        let mut op = Operation::default();
        op.name = "Bob's part (G20 S50)".into();
        op.tabs = 2;
        op.corner_lock = true;
        op.tool.end_delay = 0.25;
        d.operations.push(op);
        let tp = generate(&d);
        let post = builtin_posts().into_iter().find(|p| p.name.contains("Torchmate")).unwrap();
        for units in [Units::Inch, Units::Mm] {
            let mut m = crate::library::builtin_machines().into_iter().find(|m| m.name.contains("Torchmate 4400")).unwrap();
            m.units = units;
            let g = post.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "bob's job" }).unwrap();
            let code: Vec<&str> = g.lines().filter(|l| !l.starts_with('\'')).collect();
            assert_eq!(code[..3], [if units == Units::Inch { "G70" } else { "G71" }, "G90", "M06 T1"], "{g}");
            assert_eq!(code.last(), Some(&"M02"), "{g}");
            for l in &code {
                let (first, rest) = l.split_once(' ').unwrap_or((l, ""));
                let ok = match first {
                    "G70" | "G71" | "G90" | "M64" | "M65" | "M02" => rest.is_empty(),
                    "M06" => rest == "T1",
                    "G04" => rest == "D250",
                    "G00" => rest.starts_with('X') && !rest.contains(['F', 'I']),
                    "G01" | "G02" | "G03" => rest.starts_with('X') && rest.contains('Y') && (first == "G01" || rest.contains('I') && rest.contains('J')),
                    _ => false,
                };
                assert!(ok && !l.contains(['(', ')', 'Z', 'P', 'H', 'S']), "{l}\n{g}");
            }
            // No arc ends where it starts.
            let ends: Vec<&str> = code.iter().filter(|l| l.contains(" X")).map(|l| l.split(" I").next().unwrap().split_once(' ').unwrap().1.split(" F").next().unwrap()).collect();
            assert!(g.contains("G02") && g.contains("G03") && ends.windows(2).all(|w| w[0] != w[1]), "{g}");
            // The torch is off for every rapid, and every cut starts with its feed.
            let mut on = false;
            for w in code.windows(2) {
                on = w[0] == "M64" || on && w[0] != "M65";
                assert!(!(on && w[1].starts_with("G00")), "{g}");
                assert!(w[0] != "M64" || w[1].contains(" F"), "{g}");
            }
            assert_eq!(g.matches("\nM64\n").count(), tp.cuts.len());
            let dry = dry_run(&g, &post.comment);
            assert!(dry.starts_with("'DRY RUN") && !dry.lines().any(|l| l.starts_with("M64")) && dry.contains("\n'dry run: M64\n"), "{dry}");
        }
    }

    #[test]
    fn drill_marks_fire_at_their_own_height() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))], None);
        // A 0.6 mm hole: smaller than the kerf, so it becomes a drill mark.
        d.add_entity(l, vec![Contour::circle(v2(50.0, 25.0), 0.3)], None);
        let mut op = Operation::default();
        op.mark.delay = 0.25;
        op.mark.height = 0.5 * 25.4 / 10.0; // 0.05"
        d.operations.push(op);
        let tp = generate(&d);
        assert!(tp.cuts.iter().any(|c| c.mark), "the tiny hole should be a drill mark");
        let posts = builtin_posts();
        let m = crate::library::builtin_machines().remove(0);
        let g = posts[0].run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "test" }).unwrap();
        let mark = &g[g.find("drill mark").expect("drill mark comment")..];
        let mark = &mark[..mark.find("M5").unwrap()];
        assert!(mark.contains("Z0.05"), "mark height in the pierce block: {mark}");
        assert!(mark.contains("P0.25"), "mark time as the dwell: {mark}");
        // The torch is lit at mark height and must not drop to cut height before it goes out.
        let after_fire = &mark[mark.find("M3").unwrap()..];
        assert!(!after_fire.contains("G1 Z"), "lit torch lowered onto the mark: {mark}");
    }

    #[test]
    fn machines_without_z_or_thc_get_no_probing_or_thc() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))], None);
        d.operations.push(Operation::default()); // default tool: IHS and THC on
        let tp = generate(&d);
        let m = crate::library::builtin_machines().into_iter().find(|m| !m.has_z && m.post.contains("FireControl")).expect("no-Z Langmuir");
        let fc = builtin_posts().into_iter().find(|p| p.name.contains("FireControl")).unwrap();
        let g = fc.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
        assert!(!g.contains("G38") && !g.contains(" Z") && !g.lines().any(|l| l.trim() == "H1"), "{g}");
        assert!(g.contains("M3"));
    }

    #[test]
    fn dry_run_catches_packed_words_and_keeps_comments_valid() {
        let g = "G90\nN10M3S1000\nm03\nG1X1H1\nM3 (fire)\nM30\n";
        let d = dry_run(g, "({text})");
        for l in d.lines() {
            let code = l.split('(').next().unwrap().to_ascii_uppercase();
            assert!(!crate::gcode::words(&code).into_iter().any(|(c, n)| (c == 'M' && (n == 3.0 || n == 4.0)) || (c == 'H' && n == 1.0)), "{l}");
            // One comment per line, never nested.
            assert!(l.matches('(').count() <= 1, "{l}");
        }
        assert!(d.contains("M30") && d.contains("G90"));
    }

    #[test]
    fn sliver_arcs_never_become_full_circles() {
        // An arc whose ends meet (left by slicing) must not be posted as a 360° circle.
        let a = v2(10.0, 0.0);
        let mv = Move::Arc { to: a + v2(1e-9, 0.0), c: V2::ZERO, ccw: true };
        let Seg::Arc { sweep, .. } = mv.seg(a) else { panic!() };
        assert!(sweep.abs() < 1e-6, "{sweep}");
        let fc = builtin_posts().into_iter().find(|p| p.name.contains("FireControl")).unwrap();
        assert!(fc.split_move(a, &mv).len() <= 1);
    }

    #[test]
    fn thc_lock_to_the_end_of_a_cut_is_released() {
        // QtPlasmaC holds M62 P2 (THC off) until M63 P2: a lock that runs into the lead-out
        // must be released before the next cut.
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))], None);
        let mut op = Operation::default();
        op.corner_lock = true;
        d.operations.push(op);
        let tp = generate(&d);
        let m = crate::library::builtin_machines().into_iter().find(|m| m.post.contains("QtPlasmaC")).unwrap();
        let qt = builtin_posts().into_iter().find(|p| p.name.contains("QtPlasmaC")).unwrap();
        let g = qt.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "t" }).unwrap();
        let locks = g.matches("M62 P2").count();
        assert!(locks > 0, "corner lock should be used: {g}");
        assert_eq!(locks, g.matches("M63 P2").count(), "every lock released: {g}");
    }

    #[test]
    fn names_cannot_inject_gcode() {
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 50.0))], None);
        let mut op = Operation::default();
        op.name = "Outer\nG92 X0 Y0\r\nG0 X-40 Y-40\nM3 ; (x)".into();
        op.tool.name = "tool\nG0 X77".into();
        d.operations.push(op);
        d.sheet.material = "steel\nG0 Z-9".into();
        let tp = generate(&d);
        let m = crate::library::builtin_machines().remove(0);
        for post in builtin_posts() {
            let g = post.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "job\nG0 X99 Y99" }).unwrap();
            for bad in ["G92 X0 Y0", "G0 X-40", "G0 X99", "G0 X77", "G0 Z-9"] {
                assert!(!g.lines().any(|l| l.trim_start().trim_start_matches(|c: char| c == 'N' || c.is_ascii_digit()).trim_start().starts_with(bad)), "{} let '{bad}' through:\n{g}", post.name);
            }
            // Exactly the program's own M3s: one per cut.
            let strip = |l: &str| l.trim_start().trim_start_matches(|c: char| c == 'N' || c.is_ascii_digit()).trim_start().to_string();
            assert_eq!(g.lines().filter(|l| { let w = strip(l); let first = w.split_whitespace().next().unwrap_or(""); first == "M3" || first == "M03" || first == "M64" }).count(), tp.cuts.len(), "{}:\n{g}", post.name);
        }
    }
    #[test]
    fn tab_restarts_pierce_properly() {
        // Past a tab the torch lands on solid metal: it must probe, rise to pierce height and wait
        // the pierce delay, not just relight at cut height.
        let mut d = Document::default();
        let l = d.default_layer();
        d.add_entity(l, vec![Contour::rect(v2(0.0, 0.0), v2(100.0, 100.0))], None);
        let mut op = Operation::default();
        op.tabs = 3;
        op.tab_width = 2.0;
        op.tool.pierce_delay = 0.5;
        d.operations.push(op);
        let tp = generate(&d);
        assert_eq!(tp.cuts.len(), 4);
        let m = crate::library::builtin_machines().remove(0);
        let post = builtin_posts().into_iter().find(|p| p.name.contains("FireControl")).unwrap();
        let g = post.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "tabs" }).unwrap();
        assert_eq!(g.matches("G38.2").count(), 4, "{g}");
        assert_eq!(g.matches("G4 P0.5").count(), 4, "{g}");
        for post in builtin_posts() {
            let g = post.run(&PostInput { doc: &d, toolpath: &tp, machine: &m, filename: "tabs" }).unwrap();
            if g.contains("G4 P") {
                assert_eq!(g.matches("G4 P0.5").count(), 4, "{}:\n{g}", post.name);
            }
        }
    }
}
