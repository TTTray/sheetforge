//! Reading G-code: the words of a line and what the common ones mean, in every dialect
//! SheetForge writes or opens. The simulation, the preview of an opened program and the dry run
//! all read through here.

use crate::geom::{V2, v2};

/// The words of a line without its comments: `N10M3S1000` gives N10, M3, S1000. (Spaces between
/// words are optional, so a word ends where the next letter starts.)
///
/// Comments are in brackets, or run to the end of the line from a `;` or (Lincoln's Accumove) a
/// `'`. The Accumove can also give the middle of an arc as a point, `CX1 CY2`: that comes out as
/// small `x` and `y`.
pub fn words(line: &str) -> Vec<(char, f64)> {
    let mut code: Vec<char> = vec![];
    let mut depth = 0;
    for ch in line.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' | '\'' | '‘' if depth == 0 => break,
            _ if depth == 0 && !ch.is_whitespace() => code.push(ch.to_ascii_uppercase()),
            _ => {}
        }
    }
    let mut out = vec![];
    let mut centre = false;
    let mut k = 0;
    while k < code.len() {
        let l = code[k];
        k += 1;
        if !l.is_ascii_alphabetic() {
            continue;
        }
        let from = k;
        while k < code.len() && (code[k].is_ascii_digit() || matches!(code[k], '.' | '-' | '+')) {
            k += 1;
        }
        // (`CX1 Y2` means the same as `CX1 CY2`.)
        centre |= l == 'C' && matches!(code.get(k), Some('X' | 'Y'));
        if let Ok(v) = code[from..k].iter().collect::<String>().parse::<f64>() {
            out.push((if centre { l.to_ascii_lowercase() } else { l }, v));
        }
    }
    out
}

/// How a program says where an arc's centre is.
#[derive(Clone, Copy, Debug, Default)]
pub struct ArcWords {
    /// I and J: from the arc's start (or, after `G90.1`, a place on the table).
    pub i: Option<f64>,
    pub j: Option<f64>,
    /// CX and CY: a place on the table.
    pub cx: Option<f64>,
    pub cy: Option<f64>,
    /// R: only the radius; negative for the long way round.
    pub r: Option<f64>,
}

impl ArcWords {
    pub fn scaled(&self, k: f64) -> ArcWords {
        let m = |v: Option<f64>| v.map(|v| v * k);
        ArcWords { i: m(self.i), j: m(self.j), cx: m(self.cx), cy: m(self.cy), r: m(self.r) }
    }
    pub fn take(&mut self, letter: char, v: f64) {
        match letter {
            'I' => self.i = Some(v),
            'J' => self.j = Some(v),
            'x' => self.cx = Some(v),
            'y' => self.cy = Some(v),
            'R' => self.r = Some(v),
            _ => {}
        }
    }
    /// Is there a centre (so an arc back to where it began is a whole circle)?
    pub fn has_centre(&self) -> bool {
        self.i.is_some() || self.j.is_some() || self.cx.is_some() || self.cy.is_some()
    }
    pub fn centre(&self, from: V2, to: V2, ccw: bool, ij_places: bool) -> V2 {
        if let Some(r) = self.r.filter(|_| !self.has_centre()) {
            // The centre is square off the middle of the chord, on the side that makes the arc
            // turn the right way.
            let d = to - from;
            let off = (r * r - d.len2() * 0.25).max(0.0).sqrt();
            let side = if ccw == (r > 0.0) { 1.0 } else { -1.0 };
            return (from + to) * 0.5 + d.norm().perp() * (off * side);
        }
        let base = if ij_places { V2::ZERO } else { from };
        v2(self.cx.unwrap_or(base.x + self.i.unwrap_or(0.0)), self.cy.unwrap_or(base.y + self.j.unwrap_or(0.0)))
    }
}

/// Each time this line switches the torch on (`M3`, `M4`, or the Accumove's `M64`) or off (`M5`,
/// `M65`), in order. `M64 P1` and `M65 P1` are LinuxCNC's, for some other output.
pub fn torch(words: &[(char, f64)]) -> impl Iterator<Item = bool> + '_ {
    words.iter().enumerate().filter_map(|(k, &(l, v))| match (l, v as i32) {
        ('M', 3 | 4) => Some(true),
        ('M', 5) => Some(false),
        ('M', 64 | 65) if words.get(k + 1).is_none_or(|w| w.0 != 'P') => Some(v < 65.0),
        _ => None,
    })
}

/// Does this line fire the torch, even if it stops it again?
pub fn fires(words: &[(char, f64)]) -> bool {
    torch(words).any(|on| on)
}

/// Millimetres per unit, if this line sets the units: `G20`/`G21`, or `G70`/`G71` as the
/// Accumove (and older controllers) have it. There `G20 S50` scales the program instead.
pub fn units(words: &[(char, f64)]) -> Option<f64> {
    let scales = words.iter().any(|w| w.0 == 'S');
    words.iter().rev().find_map(|&(l, v)| match (l, (v * 10.0).round() as i32) {
        ('G', 200) if !scales => Some(25.4),
        ('G', 700) => Some(25.4),
        ('G', 210 | 710) => Some(1.0),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_come_apart_in_every_dialect() {
        assert_eq!(words("N10M3S1000"), [('N', 10.0), ('M', 3.0), ('S', 1000.0)]);
        assert_eq!(words("g1 x-1.5 y+2 (up to X9) ; Z3"), [('G', 1.0), ('X', -1.5), ('Y', 2.0)]);
        // From the Accumove's manual, and as Torchmate's own importer writes arcs.
        assert_eq!(words("G70 'Units: Inches X5"), [('G', 70.0)]);
        assert_eq!(words("'M64 is the torch"), []);
        assert_eq!(words("‘gasket head assembly G1"), []);
        for arc in ["G03X0.793Y1.168CX0.881Y1.256", "G03 X0.793 Y1.168 CX0.881 CY1.256"] {
            assert_eq!(words(arc), [('G', 3.0), ('X', 0.793), ('Y', 1.168), ('x', 0.881), ('y', 1.256)], "{arc}");
        }
    }

    #[test]
    fn arc_centres_in_every_dialect() {
        let c = |line: &str, ccw: bool, places: bool| {
            let mut a = ArcWords::default();
            words(line).into_iter().for_each(|(l, v)| a.take(l, v));
            a.centre(v2(10.0, 0.0), v2(0.0, 10.0), ccw, places)
        };
        // A quarter turn about zero, said four ways.
        for (line, places) in [("G3 X0 Y10 I-10 J0", false), ("G3 X0 Y10 CX0 CY0", false), ("G3 X0 Y10 I0 J0", true), ("G3 X0 Y10 R10", false)] {
            assert!(c(line, true, places).near(v2(0.0, 0.0), 1e-9), "{line}");
        }
        // The same ends and radius turning the other way, and the long way round.
        assert!(c("G2 X0 Y10 R10", false, false).near(v2(10.0, 10.0), 1e-9));
        assert!(c("G3 X0 Y10 R-10", true, false).near(v2(10.0, 10.0), 1e-9));
        // A radius a hair too small for its ends (rounding) is a half circle.
        assert!(c("G3 X0 Y10 R7.071", true, false).near(v2(5.0, 5.0), 1e-9));
    }

    #[test]
    fn torch_and_units_in_every_dialect() {
        let t = |l: &str| torch(&words(l)).last();
        assert_eq!([t("M3 $0 S1"), t("M03"), t("M64"), t("M5"), t("M65"), t("G1 X64")], [Some(true), Some(true), Some(true), Some(false), Some(false), None]);
        assert_eq!([t("M64 P3"), t("M65 P3"), t("M62 P2"), t("M30")], [None; 4]);
        // A spot mark on one line fires, and so does one with a dwell in it.
        let f = |l: &str| fires(&words(l));
        assert_eq!([f("M3 S1 G4 P0.2 M5"), f("M64 G4 P0.2 M65"), f("M64 P1"), f("M5"), f("(M3)")], [true, true, false, false, false]);
        let u = |l: &str| units(&words(l));
        assert_eq!([u("G20"), u("G21 G90"), u("G70"), u("G71"), u("G20 S50"), u("G2 X1")], [Some(25.4), Some(1.0), Some(25.4), Some(1.0), None, None]);
    }
}
