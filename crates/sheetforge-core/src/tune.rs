//! Tuning: small test cuts that find the real speed, cut height, pierce delay and kerf for one
//! cutter and metal, and the cut chart row they add up to.
//!
//! Three of the tests are a row of lines on a coupon, each cut with a slightly different value;
//! you look at the coupon and pick the best line. (Lincoln's Torchmates come with a test like
//! this for speed.) The kerf test is a square with a hole, to measure. Each test is a small job
//! of its own, so it goes through the same toolpath, post and simulation as any other.

use crate::cam::{self, CutSide, Lead, Operation, Tool, Toolpath};
use crate::doc::{Document, Units};
use crate::geom::{Contour, V2, v2};
use crate::job::{self, Setup};
use crate::library::{self, Library, Machine};
use crate::post::Post;
use serde::{Deserialize, Serialize};

const IN: f64 = 25.4;
/// Clear metal between the coupon and the corner of the scrap: room for the outline's lead-in.
const EDGE: f64 = 0.4 * IN;
/// The most lines on one coupon.
pub const MAX_LINES: usize = 15;

/// What a test finds, in the order to do them: each uses what the ones before it found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Test {
    Speed,
    Height,
    Delay,
    Kerf,
}

impl Test {
    pub const ALL: [Test; 4] = [Test::Speed, Test::Height, Test::Delay, Test::Kerf];

    pub fn label(self) -> &'static str {
        match self {
            Test::Speed => "Cut speed",
            Test::Height => "Cut height",
            Test::Delay => "Pierce delay",
            Test::Kerf => "Kerf",
        }
    }

    /// For file names.
    pub fn slug(self) -> &'static str {
        match self {
            Test::Speed => "speed-test",
            Test::Height => "height-test",
            Test::Delay => "pierce-test",
            Test::Kerf => "kerf-test",
        }
    }

    /// The number in the cut chart this test is about.
    pub fn value(self, t: &Tool) -> f64 {
        match self {
            Test::Speed => t.feed,
            Test::Height => t.cut_height,
            Test::Delay => t.pierce_delay,
            Test::Kerf => t.kerf,
        }
    }

    pub fn set(self, t: &mut Tool, v: f64) {
        match self {
            Test::Speed => t.feed = v,
            Test::Height => t.cut_height = v,
            Test::Delay => t.pierce_delay = v,
            Test::Kerf => t.kerf = v,
        }
    }

    /// The value without its unit: "120", "0.06", "0.5".
    pub fn short(self, v: f64, u: Units) -> String {
        let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        match self {
            Test::Speed => format!("{:.0}", u.from_mm(v)),
            Test::Height | Test::Kerf => trim(format!("{:.*}", if u == Units::Inch { 3 } else { 2 }, u.from_mm(v))),
            Test::Delay => trim(format!("{v:.2}")),
        }
    }

    pub fn unit(self, u: Units) -> &'static str {
        match self {
            Test::Speed => u.feed_suffix(),
            Test::Height | Test::Kerf => u.suffix(),
            Test::Delay => "s",
        }
    }

    pub fn show(self, v: f64, u: Units) -> String {
        format!("{} {}", self.short(v, u), self.unit(u))
    }

    /// What the smallest change worth typing is, in the units the value is kept in.
    fn grain(self, u: Units) -> f64 {
        match self {
            Test::Speed => u.to_mm(if u == Units::Inch { 1.0 } else { 10.0 }),
            Test::Height | Test::Kerf => u.to_mm(if u == Units::Inch { 0.001 } else { 0.01 }),
            Test::Delay => 0.01,
        }
    }

    /// What to look for on the coupon: (what's wrong, how it looks), with the good one in the
    /// middle.
    pub fn signs(self) -> [(&'static str, &'static str); 3] {
        match self {
            Test::Speed => [
                ("Too slow", "thick, bubbly dross along the bottom, and a wide slot"),
                ("Just right", "hardly any dross, and it picks off easily; the slot is as wide at the bottom as at the top"),
                ("Too fast", "a thin, hard bead stuck to the bottom edge, or it didn't cut through"),
            ],
            Test::Height => [
                ("Too high", "the slot is wider at the top than at the bottom, and the top edge is rounded"),
                ("Just right", "the slot is the same width top and bottom"),
                ("Too low", "the slot is wider at the bottom, or the torch drags"),
            ],
            Test::Delay => [
                ("Too long", "a big crater where the line starts; on thin metal the arc can go out"),
                ("Just right", "cut through from the very start of the line"),
                ("Too short", "the torch moves off before it's through: the start of the line isn't cut, and sparks come back up"),
            ],
            Test::Kerf => [
                ("Dross", "knock it off before you measure"),
                ("Measure", "in the middle of the sides, not at the corners"),
                ("Hole", "measure across it in two directions and use the average"),
            ],
        }
    }

    /// Which line to pick.
    pub fn choose(self) -> &'static str {
        match self {
            Test::Speed => "Pick the fastest line that is still clean.",
            Test::Height => "Pick the line whose slot is most nearly the same width top and bottom.",
            Test::Delay => "Pick the shortest delay that still cut through right from the start.",
            Test::Kerf => "Measure the square and the hole.",
        }
    }
}

/// The values the lines of a test are cut with, evenly spread from the first to the last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ladder {
    pub first: f64,
    pub last: f64,
    pub count: usize,
    /// The line the user liked best.
    pub picked: Option<usize>,
    /// The value in use came from a coupon: this one, or the one before a closer look.
    pub tested: bool,
}

impl Ladder {
    pub fn values(&self, test: Test, u: Units) -> Vec<f64> {
        let n = self.count.clamp(1, MAX_LINES);
        let g = test.grain(u);
        (0..n).map(|i| self.first + (self.last - self.first) * i as f64 / (n - 1).max(1) as f64).map(|v| (v / g).round() * g).collect()
    }

    /// `below` and `above` steps round the middle value, the safest first: slow before fast (too
    /// fast doesn't get through and blows back at the torch), long delays before short ones for
    /// the same reason, and high before low (too low drags the tip).
    fn around(test: Test, middle: f64, step: f64, below: usize, above: usize, low: f64, high: f64) -> Ladder {
        let room = |space: f64| (space / step + 1e-6).floor().max(0.0) as usize;
        let above = above.min(room(high - middle));
        let below = below.min(room(middle - low));
        let (lo, hi) = (middle - below as f64 * step, middle + above as f64 * step);
        let (first, last) = if test == Test::Speed { (lo, hi) } else { (hi, lo) };
        Ladder { first, last, count: below + above + 1, picked: None, tested: false }
    }

    /// The first try: wide steps round the cut chart's value. `fastest` is the table's top speed.
    pub fn wide(test: Test, value: f64, u: Units, fastest: f64) -> Ladder {
        let (share, least, below, above) = match test {
            Test::Speed => (0.08, test.grain(u), 4, 4),
            Test::Delay => (0.2, 0.05, 3, 2),
            _ => (0.2, test.grain(u) * 5.0, 2, 2),
        };
        let (low, high) = Ladder::limits(test, value, fastest);
        let unit = test.unit_size(u);
        let step = (nice(value / unit * share) * unit).max(least);
        // A round number near the chart's, and not past the top speed.
        let steps = (value / step + 1e-6).round().min((high / step + 1e-6).floor()).max(1.0);
        let middle = (steps * step).max(low);
        Ladder::around(test, middle, step, below, above, low, high)
    }

    /// A second try: steps half as big, round the line that was picked. None when the steps are
    /// already as fine as makes a difference.
    pub fn closer(&self, test: Test, u: Units, fastest: f64) -> Option<Ladder> {
        let v = self.values(test, u);
        let middle = *v.get(self.picked?)?;
        let unit = test.unit_size(u);
        let was = (self.last - self.first).abs() / (self.count.max(2) - 1) as f64;
        let least = if test == Test::Delay { 0.02 } else { test.grain(u) * 2.0 };
        let step = (nice(was / unit / 2.0) * unit).max(least);
        let (low, high) = Ladder::limits(test, middle, fastest);
        (step < was * 0.9).then(|| Ladder { tested: true, ..Ladder::around(test, middle, step, 3, 3, low, high) })
    }

    fn limits(test: Test, value: f64, fastest: f64) -> (f64, f64) {
        match test {
            Test::Speed => (value * 0.2, fastest),
            // Never down to where the tip is sure to drag.
            Test::Height => ((value * 0.5).max(0.5), f64::INFINITY),
            _ => (0.01, f64::INFINITY),
        }
    }

    /// Why these lines can't be cut, if they can't.
    pub fn problem(&self, test: Test, u: Units, fastest: f64) -> Option<String> {
        if !(2..=MAX_LINES).contains(&self.count) {
            return Some(format!("Use 2 to {MAX_LINES} lines."));
        }
        let v = self.values(test, u);
        if v.iter().any(|x| !x.is_finite() || *x < 0.0 || (*x <= 0.0 && test != Test::Delay)) {
            return Some("Every line needs a value above 0.".into());
        }
        if v.windows(2).any(|w| (w[0] - w[1]).abs() < 1e-9) {
            return Some("The first and last values are too close together: some lines would be the same.".into());
        }
        if test == Test::Speed && v.iter().any(|x| *x > fastest * 1.001) {
            return Some(format!("This table's top speed is {}.", test.show(fastest, u)));
        }
        None
    }
}

impl Test {
    fn unit_size(self, u: Units) -> f64 {
        if self == Test::Delay { 1.0 } else { u.scale() }
    }
}

/// The nearest of 1, 2, 5, 10, 20, 50… (steps people would choose themselves).
fn nice(x: f64) -> f64 {
    if !(x > 0.0) {
        return 0.0;
    }
    let p = 10f64.powf(x.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).min_by(|a, b| (a / x).ln().abs().total_cmp(&(b / x).ln().abs())).unwrap_or(x)
}

/// The kerf test: a square with a round hole, and what they measured.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KerfTest {
    pub square: f64,
    pub hole: f64,
    /// The kerf the program that was cut allowed for.
    pub cut_with: f64,
    pub measured_square: f64,
    pub measured_hole: f64,
    /// Its result is in the numbers.
    pub used: bool,
}

impl Default for KerfTest {
    fn default() -> Self {
        // Big enough that the torch gets up to speed round the hole.
        KerfTest { square: 2.5 * IN, hole: 1.25 * IN, cut_with: 0.0, measured_square: 2.5 * IN, measured_hole: 1.25 * IN, used: false }
    }
}

/// What the measured square and hole say.
#[derive(Clone, Debug, PartialEq)]
pub struct KerfReading {
    pub kerf: f64,
    pub from_square: f64,
    pub from_hole: f64,
    /// Readings that can't be right. The kerf isn't to be used.
    pub wrong: Option<String>,
    pub caution: Option<&'static str>,
}

impl KerfTest {
    pub fn measured(&self) -> bool {
        self.measured_square != self.square || self.measured_hole != self.hole
    }

    pub fn reading(&self, u: Units) -> KerfReading {
        // The torch ran half a kerf outside the square and inside the hole. If the real slot is
        // wider than that kerf, the square comes out smaller and the hole bigger.
        let from_square = self.cut_with - (self.measured_square - self.square);
        let from_hole = self.cut_with - (self.hole - self.measured_hole);
        let kerf = ((from_square + from_hole) / 2.0).max(0.0);
        // Readings way off the test part are a units mix-up or a typo, not a kerf.
        let off = |got: f64, want: f64| ((got - want) / want).abs() > 0.2;
        let wrong = (off(self.measured_square, self.square) || off(self.measured_hole, self.hole) || !(0.25..=5.0).contains(&kerf)).then(|| {
            let other = if u == Units::Inch { "mm" } else { "inches" };
            format!("Those are far off the {} square and {} hole of the test, so they can't be right. Were they measured in {other}?", Test::Kerf.show(self.square, u), Test::Kerf.show(self.hole, u))
        });
        let caution = ((from_square - from_hole).abs() > 0.02 * IN).then_some("The square and the hole don't agree. If the edges lean, do the speed and height tests again first; if not, measure again.");
        KerfReading { kerf, from_square, from_hole, wrong, caution }
    }
}

/// How a test changes the value from line to line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// It's in the program.
    Program,
    /// The controller keeps this one, so the program stops before each line for the operator to
    /// type the next value on its screen.
    Stops,
}

/// Can this table do the test, and how?
pub fn how(test: Test, m: &Machine, post: &Post) -> Result<How, String> {
    let blocks = [&post.pierce, &post.op_start].map(|s| s.as_str()).concat();
    let has = |name: &str| blocks.contains(&format!("{{{name}")) || blocks.contains(&format!("{{?{name}}}"));
    let stops = || if post.stop.trim().is_empty() { Err(format!("The post \"{}\" doesn't put the {} in the program and can't stop for you to change it: set it on the controller, from your cutter's chart.", post.name, test.label().to_lowercase())) } else { Ok(How::Stops) };
    match test {
        Test::Speed | Test::Kerf => Ok(How::Program),
        Test::Height if !m.has_z => Err("This table has no powered Z, so there's nothing to test here: set the torch height by hand with a gauge, from your cutter's chart.".into()),
        Test::Height | Test::Delay if post.controller_z => stops(),
        Test::Height if has("cut_height") => Ok(How::Program),
        Test::Delay if has("pierce_delay") => Ok(How::Program),
        _ => stops(),
    }
}

/// Where the lines of a coupon are, from its bottom left corner. The first line is the longest,
/// so the tall side of the coupon says which end is which even when it's turned over (which is
/// how you look at the dross).
#[derive(Clone, Debug, PartialEq)]
pub struct Coupon {
    pub outline: Vec<V2>,
    /// (start, end) of each line, all cut in the same direction: the plasma swirls, so a line
    /// cut the other way has its good side on the other side.
    pub lines: Vec<(V2, V2)>,
}

impl Coupon {
    pub fn size(&self) -> V2 {
        self.outline.iter().fold(V2::ZERO, |a, p| v2(a.x.max(p.x), a.y.max(p.y)))
    }
}

/// Everything about one cutter and metal being tuned. Kept between sessions: there's a walk to
/// the table between setting a test up and reading it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tuning {
    /// The numbers so far: a cut chart row to begin with, better after each test.
    pub tool: Tool,
    pub speed: Ladder,
    pub height: Ladder,
    pub delay: Ladder,
    #[serde(default)]
    pub kerf: KerfTest,
    /// Cut the coupon out of the sheet, to turn it over.
    #[serde(default = "yes")]
    pub cut_free: bool,
}

fn yes() -> bool {
    true
}

/// One test, ready to post.
#[derive(Clone, Debug)]
pub struct TestJob {
    pub doc: Document,
    pub toolpath: Toolpath,
    pub how: How,
    /// The value of each line (none for the kerf test).
    pub values: Vec<f64>,
}

impl Tuning {
    /// Start from a cut chart row.
    pub fn new(tool: Tool, m: &Machine, u: Units) -> Tuning {
        let wide = |t: Test| Ladder::wide(t, t.value(&tool), u, m.rapid);
        let (speed, height, delay) = (wide(Test::Speed), wide(Test::Height), wide(Test::Delay));
        let kerf = KerfTest { cut_with: tool.kerf, ..Default::default() };
        Tuning { tool, speed, height, delay, kerf, cut_free: true }
    }

    /// The lines of a test (the kerf test has none).
    pub fn ladder(&self, t: Test) -> Option<&Ladder> {
        match t {
            Test::Speed => Some(&self.speed),
            Test::Height => Some(&self.height),
            Test::Delay => Some(&self.delay),
            Test::Kerf => None,
        }
    }
    pub fn ladder_mut(&mut self, t: Test) -> Option<&mut Ladder> {
        match t {
            Test::Speed => Some(&mut self.speed),
            Test::Height => Some(&mut self.height),
            Test::Delay => Some(&mut self.delay),
            Test::Kerf => None,
        }
    }

    pub fn done(&self, t: Test) -> bool {
        self.ladder(t).map_or(self.kerf.used, |l| l.tested)
    }

    /// The user liked line `i` best: its value is the one to use from here on.
    pub fn pick(&mut self, t: Test, i: usize, u: Units) {
        let Some(l) = self.ladder_mut(t) else { return };
        let Some(&v) = l.values(t, u).get(i) else { return };
        (l.picked, l.tested) = (Some(i), true);
        t.set(&mut self.tool, v);
    }

    /// A starting number was changed by hand: spread that test round it again.
    pub fn respread(&mut self, t: Test, u: Units, fastest: f64) {
        let l = Ladder::wide(t, t.value(&self.tool), u, fastest);
        match self.ladder_mut(t) {
            Some(x) => *x = l,
            None => self.kerf = KerfTest { cut_with: self.tool.kerf, ..Default::default() },
        }
    }

    /// Use the measured kerf.
    pub fn use_kerf(&mut self, u: Units) {
        let r = self.kerf.reading(u);
        if r.wrong.is_none() {
            self.tool.kerf = r.kerf;
            self.kerf.used = true;
        }
    }

    /// The kerf program is being saved: what's measured next was cut with today's kerf.
    pub fn kerf_was_cut(&mut self) {
        if self.kerf.cut_with == self.tool.kerf {
            return; // the same program again
        }
        self.kerf = KerfTest { cut_with: self.tool.kerf, ..Default::default() };
    }

    pub fn coupon(&self, t: Test, u: Units) -> Coupon {
        let Some(l) = self.ladder(t) else {
            let s = self.kerf.square;
            return Coupon { outline: vec![v2(0.0, 0.0), v2(s, 0.0), v2(s, s), v2(0.0, s)], lines: vec![] };
        };
        let v = l.values(t, u);
        let gap = (0.5 * IN).max(1.25 * self.tool.thickness);
        let (long, short) = if t == Test::Delay {
            // Only the start matters.
            (1.75 * IN, 1.0 * IN)
        } else {
            // Long enough to be at full speed for most of it: 0.6 s of cutting at the fastest.
            let top = if t == Test::Speed { v.iter().copied().fold(0.0, f64::max) } else { self.tool.feed };
            let short = (top / 60.0 * 0.6).clamp(3.0 * IN, 6.0 * IN);
            (short + 1.5 * IN, short)
        };
        let n = v.len();
        let at = |i: usize| {
            let x = gap + i as f64 * gap;
            (v2(x, gap), v2(x, gap + long + (short - long) * i as f64 / (n - 1).max(1) as f64))
        };
        let lines: Vec<(V2, V2)> = (0..n).map(at).collect();
        // The top edge runs along the ends of the lines.
        let slope = if n > 1 { (short - long) / (n - 1) as f64 / gap } else { 0.0 };
        let w = (n + 1) as f64 * gap;
        let top = 2.0 * gap + long;
        let outline = vec![v2(0.0, 0.0), v2(w, 0.0), v2(w, top + slope * (w - gap)), v2(0.0, top - slope * gap)];
        Coupon { outline, lines }
    }

    /// The scrap this test needs, from the corner where the torch is zeroed.
    pub fn scrap(&self, t: Test, u: Units) -> V2 {
        self.coupon(t, u).size() + v2(2.0 * EDGE, 2.0 * EDGE)
    }

    /// Build a test for a machine. What the program says is in the machine's own units, like
    /// its screen; `u` is what the values are rounded in.
    pub fn job(&self, t: Test, lib: &Library, machine: &str, u: Units) -> Result<TestJob, String> {
        let mut doc = Document { machine: machine.into(), units: u, ..Default::default() };
        let setup = Setup::of(&doc, lib)?;
        let how = how(t, setup.machine, setup.post)?;
        let mu = setup.machine.units;
        let scrap = self.scrap(t, u);
        (doc.sheet.w, doc.sheet.h) = (scrap.x, scrap.y);
        if self.tool.has_spec() {
            (doc.sheet.material, doc.sheet.thickness) = (self.tool.material.clone(), self.tool.thickness);
        }
        let corner = v2(EDGE, EDGE);
        let plain = Operation { hole_rules: vec![], tool: self.tool.clone(), ..Default::default() };
        let coupon = self.coupon(t, u);
        let outline = Contour::polyline(&coupon.outline.iter().map(|p| *p + corner).collect::<Vec<_>>(), true);

        let Some(l) = self.ladder(t) else {
            let layer = doc.default_layer();
            let s = v2(self.kerf.square, self.kerf.square);
            doc.add_entity(layer, vec![outline, Contour::circle(corner + s * 0.5, self.kerf.hole / 2.0)], None);
            doc.operations = vec![Operation { name: "Kerf test".into(), ..plain }];
            return Ok(TestJob { toolpath: cam::generate(&doc), doc, how, values: vec![] });
        };

        if let Some(p) = l.problem(t, u, setup.machine.rapid) {
            return Err(p);
        }
        let values = l.values(t, u);
        for (i, (&v, (a, b))) in values.iter().zip(&coupon.lines).enumerate() {
            let layer = doc.add_layer(&format!("Line {}", i + 1));
            let id = doc.add_entity(layer, vec![Contour::polyline(&[*a + corner, *b + corner], false)], None);
            if let Some(e) = doc.entity_mut(id) {
                e.start_hints.push(*a + corner);
            }
            let mut op = Operation { name: format!("Line {} - {}", i + 1, t.show(v, mu)), layers: vec![layer], side: CutSide::OnLine, lead_in: Lead::none(), lead_out: Lead::none(), ..plain.clone() };
            t.set(&mut op.tool, v);
            // Height control would move the torch while speed and height are being compared.
            op.tool.thc = false;
            if how == How::Stops {
                op.stop_first = format!("set the {} to {} on the screen, then start again", t.label().to_lowercase(), t.show(v, mu));
            }
            doc.operations.push(op);
        }
        if self.cut_free {
            let layer = doc.add_layer("Coupon");
            doc.add_entity(layer, vec![outline], None);
            let mut op = Operation { name: "Cut the coupon out".into(), layers: vec![layer], ..plain };
            op.tool.thc = false;
            if t == Test::Speed {
                // The slowest line is the surest to get through.
                op.tool.feed = values.iter().copied().fold(op.tool.feed, f64::min);
            }
            if how == How::Stops {
                op.stop_first = format!("set the {} back to {}, then start again to cut the coupon out", t.label().to_lowercase(), t.show(t.value(&self.tool), mu));
            }
            doc.operations.push(op);
        }
        Ok(TestJob { toolpath: cam::generate(&doc), doc, how, values })
    }

    /// What to do at the table, in order.
    pub fn steps(&self, t: Test, lib: &Library, machine: &str, u: Units) -> Vec<String> {
        let doc = Document { machine: machine.into(), ..Default::default() };
        let Ok(setup) = Setup::of(&doc, lib) else { return vec![] };
        let (m, post) = (setup.machine, setup.post);
        let scrap = self.scrap(t, u);
        let up = |mm: f64| if u == Units::Inch { format!("{:.0}", (mm / IN - 0.05).ceil()) } else { format!("{:.0}", (mm / 10.0).ceil() * 10.0) };
        let mut v = vec![format!("Put a piece of scrap at least {} × {} {} on the table: the metal you're tuning for. Set the cutter to {:.0} A and use good consumables, because worn ones give wrong answers.", up(scrap.x), up(scrap.y), u.suffix(), self.tool.amps)];
        v.push("Move the torch to the bottom left corner of the scrap and set zero there.".into());
        let stops = how(t, m, post) == Ok(How::Stops);
        if post.controller_z {
            // As the screen shows them.
            let set = |x: Test| x.show(x.value(&self.tool), m.units);
            let mut on_screen = vec![format!("pierce height {}", Test::Height.show(self.tool.pierce_height, m.units))];
            on_screen.extend([Test::Height, Test::Delay].into_iter().filter(|x| !(stops && *x == t)).map(|x| format!("{} {}", x.label().to_lowercase(), set(x))));
            v.push(format!("Set these on the controller's screen: {}.", on_screen.join(", ")));
        }
        if post.name.contains("Torchmate") {
            v.push("Turn Sample Voltage on, and answer Yes when it asks \"Is Kerf Compensated?\"".into());
        }
        v.push("Leave the speed override at 100%, or the numbers won't mean anything.".into());
        if stops {
            let all: Vec<String> = self.ladder(t).map(|l| l.values(t, u)).unwrap_or_default().iter().map(|x| t.short(*x, m.units)).collect();
            v.push(format!("The program stops before each line. Type that line's {} on the screen, then start it again: {} {}.", t.label().to_lowercase(), all.join(", "), t.unit(m.units)));
        }
        if t == Test::Delay || t == Test::Speed {
            v.push("Stop the program at the first line that doesn't cut through. The rest would only spit metal back at the torch.".into());
        }
        v
    }

    /// The name the finished row gets unless the user types another.
    pub fn row_name(&self, u: Units) -> String {
        let t = &self.tool;
        if !t.has_spec() {
            return format!("{} (tuned)", t.name.trim_end_matches(" (tuned)"));
        }
        let thick = library::thickness_name(&t.material, t.thickness).unwrap_or_else(|| Test::Height.show(t.thickness, u));
        let cutter = if t.cutter.is_empty() { String::new() } else { format!("{} · ", t.cutter) };
        format!("{cutter}{} {thick} {:.0}A (tuned)", t.material, t.amps)
    }

    /// The finished cut chart row.
    pub fn row(&self, name: &str) -> Tool {
        let found: Vec<String> = Test::ALL.into_iter().filter(|t| self.done(*t)).map(|t| t.label().to_lowercase()).collect();
        let notes = if found.is_empty() { self.tool.notes.clone() } else { format!("From test cuts on {}: {}.", crate::util::now_string().split(' ').next().unwrap_or_default(), found.join(", ")) };
        Tool { name: name.trim().into(), notes, ..self.tool.clone() }
    }
}

impl TestJob {
    pub fn program(&self, lib: &Library, name: &str, dry: bool) -> Result<String, String> {
        let mut p = job::programs(&self.doc, &self.toolpath, lib, name, dry)?;
        Ok(p.remove(0).gcode)
    }

    /// Seconds it takes, not counting the stops.
    pub fn seconds(&self, m: &Machine) -> f64 {
        self.toolpath.stats(&self.doc, m.rapid, m.touch_off_time()).seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Level, job_check};
    use crate::sim::StepKind;

    const FAST: f64 = 300.0 * IN;

    fn shown(t: Test, l: &Ladder, u: Units) -> Vec<String> {
        l.values(t, u).iter().map(|v| t.short(*v, u)).collect()
    }

    #[test]
    fn the_first_try_uses_round_numbers_the_safest_first() {
        let u = Units::Inch;
        let w = |t: Test, v: f64| shown(t, &Ladder::wide(t, v, u, FAST), u).join(" ");
        assert_eq!(w(Test::Speed, 120.0 * IN), "80 90 100 110 120 130 140 150 160");
        assert_eq!(w(Test::Speed, 55.0 * IN), "35 40 45 50 55 60 65 70 75");
        assert_eq!(w(Test::Speed, 28.0 * IN), "20 22 24 26 28 30 32 34 36");
        // Never faster than the table goes, even when the chart is.
        assert_eq!(w(Test::Speed, 250.0 * IN), "180 200 220 240 260 280 300");
        assert_eq!(w(Test::Speed, 400.0 * IN), "100 150 200 250 300");
        assert_eq!(w(Test::Delay, 0.5), "0.7 0.6 0.5 0.4 0.3 0.2");
        assert_eq!(w(Test::Delay, 0.1), "0.2 0.15 0.1 0.05");
        assert_eq!(w(Test::Height, 0.06 * IN), "0.08 0.07 0.06 0.05 0.04");
        let mm = Units::Mm;
        assert_eq!(shown(Test::Speed, &Ladder::wide(Test::Speed, 3000.0, mm, 15000.0), mm).join(" "), "2200 2400 2600 2800 3000 3200 3400 3600 3800");
        assert_eq!(shown(Test::Height, &Ladder::wide(Test::Height, 1.5, mm, 15000.0), mm).join(" "), "2 1.8 1.6 1.4 1.2");
    }

    #[test]
    fn a_closer_look_halves_the_steps_until_theres_no_point() {
        let u = Units::Inch;
        let mut l = Ladder::wide(Test::Speed, 120.0 * IN, u, FAST);
        l.picked = Some(5);
        let mut l = l.closer(Test::Speed, u, FAST).unwrap();
        assert_eq!(shown(Test::Speed, &l, u).join(" "), "115 120 125 130 135 140 145");
        l.picked = Some(2);
        let mut l = l.closer(Test::Speed, u, FAST).unwrap();
        assert_eq!(shown(Test::Speed, &l, u).join(" "), "119 121 123 125 127 129 131");
        l.picked = Some(3);
        assert_eq!(l.closer(Test::Speed, u, FAST), None);
        assert_eq!(Ladder::wide(Test::Speed, 120.0 * IN, u, FAST).closer(Test::Speed, u, FAST), None, "nothing picked yet");
    }

    #[test]
    fn every_line_is_cut_in_order_the_same_way_with_its_own_value() {
        let lib = Library::builtin();
        let u = Units::Inch;
        for m in &lib.machines {
            for tool in lib.tools.iter().filter(|t| t.has_spec()) {
                let tu = Tuning::new(tool.clone(), m, u);
                for t in [Test::Speed, Test::Height, Test::Delay] {
                    let who = format!("{} / {} / {t:?}", m.name, tool.name);
                    let j = match tu.job(t, &lib, &m.name, u) {
                        Ok(j) => j,
                        Err(e) => {
                            assert!(t == Test::Height && !m.has_z, "{who}: {e}");
                            continue;
                        }
                    };
                    let n = j.values.len();
                    assert!((3..=9).contains(&n), "{who}: {n} lines");
                    assert_eq!(j.toolpath.cuts.len(), n + 1, "{who}");
                    for (i, c) in j.toolpath.cuts[..n].iter().enumerate() {
                        assert_eq!(c.op, i, "{who}");
                        assert!(c.end().y > c.pierce.y + 0.9 * IN, "{who}: line {i} runs up");
                        assert_eq!(t.value(&j.doc.operations[i].tool), j.values[i], "{who}");
                        if t == Test::Speed {
                            assert_eq!(c.feed, j.values[i], "{who}");
                        }
                        assert!(!c.thc, "{who}");
                    }
                    // Nothing the program check objects to, and it stays on the scrap.
                    let bad: Vec<_> = job_check(&j.doc, &j.toolpath, &lib).into_iter().filter(|f| f.level >= Level::Warn).map(|f| f.msg).collect();
                    assert!(bad.is_empty(), "{who}: {bad:?}");
                    let far = j.toolpath.cuts.iter().flat_map(|c| c.moves.iter().map(|m| m.to()).chain([c.pierce])).fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.x.min(p.y)), a.1.max((p.x - j.doc.sheet.w).max(p.y - j.doc.sheet.h))));
                    assert!(far.0 > 1.0 && far.1 < -1.0, "{who}: {far:?}");
                }
            }
        }
    }

    /// Run each test's program on each table: the torch does what the coupon says.
    #[test]
    fn the_programs_do_what_the_coupon_says() {
        let lib = Library::builtin();
        let u = Units::Inch;
        let tool = lib.tools.iter().find(|t| t.name.contains("CUT60 · Mild steel 14 ga")).unwrap();
        for m in &lib.machines {
            let tu = Tuning::new(tool.clone(), m, u);
            let doc = Document { machine: m.name.clone(), ..Default::default() };
            let setup = Setup::of(&doc, &lib).unwrap();
            for t in Test::ALL {
                let who = format!("{} {t:?}", m.name);
                let Ok(j) = tu.job(t, &lib, &m.name, u) else { continue };
                let g = j.program(&lib, "test", false).unwrap();
                let tr = job::simulate(&j.doc, &job::Program { sheet: 0, gcode: g.clone(), toolpath: j.toolpath.clone() }, setup);
                assert!(tr.warnings.is_empty(), "{who}: {:?}", tr.warnings);
                assert_eq!(tr.cuts, j.toolpath.cuts.len(), "{who}");
                let stops = g.lines().filter(|l| ["M0", "M00"].contains(&l.trim())).count();
                assert_eq!(stops, if j.how == How::Stops { j.toolpath.cuts.len() } else { 0 }, "{who}\n{g}");
                assert_eq!(j.how == How::Stops, setup.post.controller_z && matches!(t, Test::Height | Test::Delay), "{who}");
                assert!(!g.lines().any(|l| l.trim() == "H1") || t == Test::Kerf, "{who}: height control stays off");
                for (i, v) in j.values.iter().enumerate() {
                    let of = |k: StepKind| tr.steps.iter().filter(move |s| s.torch && s.cut == i + 1 && s.kind == k);
                    match t {
                        Test::Speed => {
                            let s = of(StepKind::Feed).find(|s| s.xy_len() > 10.0).unwrap();
                            assert!((s.feed - v).abs() < 0.5, "{who}: line {} at {} not {v}", i + 1, s.feed);
                        }
                        Test::Height => {
                            let s = of(StepKind::Feed).find(|s| s.xy_len() > 10.0).unwrap();
                            assert!((s.a.z - v).abs() < 0.01, "{who}: line {} at {} not {v}", i + 1, s.a.z);
                        }
                        _ => {
                            let s: f64 = of(StepKind::Dwell).map(|s| s.dur).sum();
                            assert!((s - v).abs() < 0.006, "{who}: line {} waits {s} not {v}", i + 1);
                        }
                    }
                }
                let dry = j.program(&lib, "test", true).unwrap();
                assert!(!dry.lines().any(|l| crate::gcode::fires(&crate::gcode::words(l))), "{who}");
                // Dry runs keep the stops: they're worth practising.
                assert_eq!(dry.lines().filter(|l| ["M0", "M00"].contains(&l.trim())).count(), stops, "{who}");
            }
        }
    }

    #[test]
    fn the_torchmate_is_told_what_to_type() {
        let lib = Library::builtin();
        let m = lib.machines.iter().find(|m| m.name.contains("4400")).unwrap();
        let tool = lib.tools.iter().find(|t| t.name.contains("CUT60 · Mild steel 3/16")).unwrap();
        let tu = Tuning::new(tool.clone(), m, Units::Inch);
        let g = tu.job(Test::Delay, &lib, &m.name, Units::Inch).unwrap().program(&lib, "p", false).unwrap();
        for want in ["'STOP: set the pierce delay to 0.7 s on the screen, then start again\nM00\nG00", "'STOP: set the pierce delay back to 0.5 s, then start again to cut the coupon out\nM00\nG00"] {
            assert!(g.contains(want), "{want}\n{g}");
        }
        let steps = tu.steps(Test::Delay, &lib, &m.name, Units::Inch).join("\n");
        assert!(steps.contains("pierce height 0.16 in, cut height 0.06 in.") && steps.contains("start it again: 0.7, 0.6, 0.5, 0.4, 0.3, 0.2 s."), "{steps}");
        // A metric controller is told millimetres, whatever the drawing is in.
        let q = lib.machines.iter().find(|m| m.name.contains("QtPlasmaC")).unwrap();
        let g = Tuning::new(tool.clone(), q, Units::Inch).job(Test::Height, &lib, &q.name, Units::Inch).unwrap().program(&lib, "p", false).unwrap();
        assert!(g.contains("(STOP: set the cut height to 2.03 mm on the screen, then start again)\nM0\nG0"), "{g}");
        // The speed test needs all three set first, and doesn't stop.
        let steps = tu.steps(Test::Speed, &lib, &m.name, Units::Inch).join("\n");
        assert!(steps.contains("cut height 0.06 in, pierce delay 0.5 s.") && !steps.contains("start it again"), "{steps}");
    }

    #[test]
    fn a_post_that_cant_stop_says_so_instead_of_cutting_every_line_the_same() {
        let mut lib = Library::builtin();
        lib.posts.iter_mut().for_each(|p| p.stop.clear());
        let m = lib.machines.iter().find(|m| m.name.contains("4800")).unwrap().clone();
        let tu = Tuning::new(lib.tools[2].clone(), &m, Units::Inch);
        let e = tu.job(Test::Delay, &lib, &m.name, Units::Inch).unwrap_err();
        assert!(e.contains("can't stop"), "{e}");
        assert!(tu.job(Test::Speed, &lib, &m.name, Units::Inch).is_ok());
    }

    #[test]
    fn picks_and_measurements_become_a_cut_chart_row() {
        let lib = Library::builtin();
        let (m, u) = (&lib.machines[0], Units::Inch);
        let mut tu = Tuning::new(lib.tools.iter().find(|t| t.name.contains("CUT60 · Mild steel 11 ga")).unwrap().clone(), m, u);
        assert_eq!(shown(Test::Speed, &tu.speed, u)[0], "100");
        tu.pick(Test::Speed, 3, u);
        tu.pick(Test::Delay, 99, u);
        assert_eq!((u.from_mm(tu.tool.feed).round(), tu.done(Test::Speed), tu.done(Test::Delay)), (130.0, true, false));
        // A closer look keeps what's been found until a line of the new coupon is picked, and a
        // number typed by hand is nobody's test result.
        tu.speed = tu.speed.closer(Test::Speed, u, m.rapid).unwrap();
        assert_eq!((tu.speed.picked, tu.done(Test::Speed), u.from_mm(tu.tool.feed).round()), (None, true, 130.0));
        let mut typed = tu.clone();
        typed.respread(Test::Speed, u, m.rapid);
        assert!(!typed.done(Test::Speed));
        // Cut with 0.065 in allowed; the real slot is 0.075: the square is 0.010 small and the
        // hole 0.010 big.
        assert!(!tu.kerf.measured());
        tu.kerf.measured_square = 2.49 * IN;
        tu.kerf.measured_hole = 1.26 * IN;
        let r = tu.kerf.reading(u);
        assert!((r.kerf / IN - 0.075).abs() < 1e-9 && r.wrong.is_none() && r.caution.is_none(), "{r:?}");
        tu.use_kerf(u);
        // Using it doesn't change what the same measurements say.
        assert_eq!(tu.kerf.reading(u), r);
        assert!((tu.tool.kerf / IN - 0.075).abs() < 1e-9 && tu.done(Test::Kerf));
        // The next coupon allows for the new kerf and starts with nothing measured.
        tu.kerf_was_cut();
        assert!((tu.kerf.cut_with / IN - 0.075).abs() < 1e-9 && !tu.kerf.measured() && !tu.done(Test::Kerf));
        // Read off in mm by mistake.
        tu.kerf.measured_square = 2.49 * IN * IN;
        assert!(tu.kerf.reading(u).wrong.is_some());
        let row = tu.row(&tu.row_name(u));
        assert_eq!(row.name, "CUT60 · Mild steel 11 ga 55A (tuned)");
        assert!(row.notes.starts_with("From test cuts on 2") && row.notes.ends_with(": cut speed."), "{}", row.notes);
        assert!(row.has_spec());
        // Kept between sessions.
        let back: Tuning = serde_json::from_str(&serde_json::to_string(&tu).unwrap()).unwrap();
        assert_eq!(back.tool, tu.tool);
    }
}
