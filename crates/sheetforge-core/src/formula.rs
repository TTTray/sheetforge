//! Formulas for sizes: numbers with units and fractions, names, + - * / ^, brackets and a few
//! functions. "width/2 + 1/8", "25mm", "2*d1", "sqrt(2)*hole".

use crate::doc::{Document, Prim};
use crate::sketch::{Sketch, parse_length};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A named size anything in the drawing can use.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub expr: String,
    /// A plain number (a count, an angle, a factor) rather than a length.
    #[serde(default)]
    pub number: bool,
    /// What it comes to: mm, or the number.
    #[serde(default)]
    pub value: f64,
    /// Millimetres in the unit it was written in.
    #[serde(default)]
    pub unit: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// A name formulas can use: letters, digits and _, not starting with a digit, and not a unit or
/// function.
pub fn good_name(n: &str) -> Result<(), String> {
    let mut c = n.chars();
    if !c.next().is_some_and(|c| c.is_alphabetic() || c == '_') || !c.all(|c| c.is_alphanumeric() || c == '_') {
        return Err(format!("\"{n}\" can't be a name: use letters, digits and _, starting with a letter"));
    }
    if unit_mm(n).is_some() || func(n, &[1.0, 1.0]).is_some() || n == "pi" {
        return Err(format!("\"{n}\" already means something in formulas"));
    }
    Ok(())
}

fn unit_mm(u: &str) -> Option<f64> {
    Some(match u {
        "mm" => 1.0,
        "cm" => 10.0,
        "in" | "inch" | "\"" => 25.4,
        "ft" | "'" => 304.8,
        _ => return None,
    })
}

fn func(n: &str, a: &[f64]) -> Option<f64> {
    Some(match (n, a) {
        ("sqrt", [x, ..]) => x.sqrt(),
        ("abs", [x, ..]) => x.abs(),
        ("sin", [x, ..]) => x.to_radians().sin(),
        ("cos", [x, ..]) => x.to_radians().cos(),
        ("tan", [x, ..]) => x.to_radians().tan(),
        ("round", [x, ..]) => x.round(),
        ("floor", [x, ..]) => x.floor(),
        ("ceil", [x, ..]) => x.ceil(),
        ("min", [x, y, ..]) => x.min(*y),
        ("max", [x, y, ..]) => x.max(*y),
        _ => return None,
    })
}

struct Reader<'a> {
    c: Vec<char>,
    i: usize,
    /// Millimetres in the unit plain numbers are in (0 = the answer is a plain number).
    unit: f64,
    look: &'a mut dyn FnMut(&str) -> Result<f64, String>,
    depth: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.c.get(self.i).is_some_and(|c| c.is_whitespace()) {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        self.space();
        let hit = self.c.get(self.i) == Some(&c);
        self.i += hit as usize;
        hit
    }
    fn sum(&mut self) -> Result<f64, String> {
        self.depth += 1;
        if self.depth > 60 {
            return Err("too many brackets".into());
        }
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                v += self.product()?;
            } else if self.eat('-') {
                v -= self.product()?;
            } else {
                self.depth -= 1;
                return Ok(v);
            }
        }
    }
    fn product(&mut self) -> Result<f64, String> {
        let mut v = self.power()?;
        loop {
            if self.eat('*') {
                v *= self.power()?;
            } else if self.eat('/') {
                let d = self.power()?;
                if d == 0.0 {
                    return Err("that divides by zero".into());
                }
                v /= d;
            } else {
                return Ok(v);
            }
        }
    }
    fn power(&mut self) -> Result<f64, String> {
        if self.eat('-') {
            return Ok(-self.power()?);
        }
        let v = self.item()?;
        if self.eat('^') { Ok(v.powf(self.power()?)) } else { Ok(v) }
    }
    fn number(&mut self) -> Option<f64> {
        let from = self.i;
        while self.c.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
            self.i += 1;
        }
        self.c[from..self.i].iter().collect::<String>().parse().ok()
    }
    fn word(&mut self) -> String {
        let from = self.i;
        while self.c.get(self.i).is_some_and(|c| c.is_alphanumeric() || *c == '_') {
            self.i += 1;
        }
        self.c[from..self.i].iter().collect()
    }
    fn item(&mut self) -> Result<f64, String> {
        self.space();
        let Some(&c) = self.c.get(self.i) else { return Err("it stops short".into()) };
        if self.eat('(') {
            let v = self.sum()?;
            return if self.eat(')') { Ok(v) } else { Err("a bracket isn't closed".into()) };
        }
        if c.is_ascii_digit() || c == '.' {
            let mut v = self.number().ok_or("that number can't be read")?;
            // "1 1/2": a whole number and a fraction.
            let back = self.i;
            if self.c.get(self.i).is_some_and(|c| c.is_whitespace()) {
                self.space();
                let frac = self.number().filter(|_| self.c.get(self.i) == Some(&'/')).and_then(|a| {
                    self.i += 1;
                    self.number().filter(|b| *b != 0.0).map(|b| a / b)
                });
                match frac {
                    Some(f) => v += f,
                    None => self.i = back,
                }
            }
            let back = self.i;
            self.space();
            let u = match self.c.get(self.i) {
                Some('"' | '\'') => {
                    self.i += 1;
                    self.c[self.i - 1].to_string()
                }
                _ => self.word(),
            };
            match unit_mm(&u) {
                Some(mm) if self.unit > 0.0 => return Ok(v * mm / self.unit),
                Some(_) => return Err("a length can't go in a plain number".into()),
                None if u == "deg" => return Ok(v),
                None => self.i = back,
            }
            return Ok(v);
        }
        if c.is_alphabetic() || c == '_' || c == '#' {
            self.i += (c == '#') as usize;
            let w = self.word();
            if w == "pi" {
                return Ok(std::f64::consts::PI);
            }
            if self.eat('(') {
                let mut a = vec![self.sum()?];
                while self.eat(',') {
                    a.push(self.sum()?);
                }
                if !self.eat(')') {
                    return Err("a bracket isn't closed".into());
                }
                return func(&w, &a).ok_or(format!("there's no function \"{w}\" like that"));
            }
            return (self.look)(&w);
        }
        Err(format!("\"{c}\" doesn't belong there"))
    }
}

/// Work out a formula. `unit`: millimetres in a plain number's unit, or 0 for a plain-number
/// answer. `look` gives a name's value in that unit.
pub fn eval(text: &str, unit: f64, look: &mut dyn FnMut(&str) -> Result<f64, String>) -> Result<f64, String> {
    let mut r = Reader { c: text.trim().chars().collect(), i: 0, unit, look, depth: 0 };
    let v = r.sum()?;
    r.space();
    if let Some(c) = r.c.get(r.i) {
        return Err(format!("\"{c}\" doesn't belong there"));
    }
    if v.is_finite() { Ok(v) } else { Err("that doesn't come to a number".into()) }
}

/// The names a formula uses.
pub fn names(text: &str) -> Vec<String> {
    let mut out = vec![];
    let _ = eval(text, 1.0, &mut |n| {
        out.push(n.to_string());
        Ok(1.0)
    });
    out
}

enum From {
    Param(usize),
    Dim(usize, usize),
}

/// Every name in a drawing: what it is, its formula, the unit that's in (0 = a plain number) and
/// its value now.
struct Book {
    by: HashMap<String, (From, String, f64, f64)>,
    done: HashMap<String, f64>,
}

impl Book {
    /// A name's value in mm (or as it is, for plain numbers).
    fn value(&mut self, n: &str, open: &mut Vec<String>) -> Result<f64, String> {
        if let Some(v) = self.done.get(n) {
            return Ok(*v);
        }
        let Some((_, expr, unit, now)) = self.by.get(n) else { return Err(format!("there's no size called \"{n}\"")) };
        let (expr, unit, now) = (expr.clone(), *unit, *now);
        if open.iter().any(|o| o == n) {
            return Err(format!("\"{n}\" depends on itself"));
        }
        let v = if expr.is_empty() {
            now
        } else {
            open.push(n.to_string());
            let v = self.work(&expr, unit, open).map_err(|e| if open.len() > 1 { e } else { format!("{n}: {e}") })?;
            open.pop();
            v
        };
        self.done.insert(n.to_string(), v);
        Ok(v)
    }
    fn work(&mut self, expr: &str, unit: f64, open: &mut Vec<String>) -> Result<f64, String> {
        let v = match (unit > 0.0).then(|| parse_length(expr, unit)).flatten() {
            Some(mm) => return Ok(mm),
            None => eval(expr, unit, &mut |n| {
                let v = self.value(n, open)?;
                let plain = self.by.get(n).is_some_and(|b| b.2 <= 0.0);
                Ok(if plain || unit <= 0.0 { v } else { v / unit })
            })?,
        };
        Ok(if unit > 0.0 { v * unit } else { v })
    }
}

/// The dimensions of a sketch that have a size, and so a name.
fn sized(s: &Sketch) -> impl Iterator<Item = usize> + '_ {
    s.constraints.iter().enumerate().filter(|(_, k)| k.value().is_some_and(|v| v != 0.0 || !matches!(k, crate::sketch::Constraint::HDistance(..) | crate::sketch::Constraint::VDistance(..)))).map(|(i, _)| i)
}

impl Document {
    fn sketches(&self) -> impl Iterator<Item = (usize, &Sketch)> {
        self.entities.iter().enumerate().filter_map(|(i, e)| if let Some(Prim::Sketch(s)) = &e.prim { Some((i, s)) } else { None })
    }

    /// Give every dimension without a name the next free one: d1, d2…
    pub fn name_dims(&mut self) {
        let mut taken: std::collections::HashSet<String> = self.params.iter().map(|p| p.name.clone()).collect();
        let mut need: Vec<(usize, usize)> = vec![];
        for (e, s) in self.sketches() {
            for k in sized(s) {
                match s.dims.get(k).map(|d| d.name.as_str()) {
                    // (A copied sketch brings names that are already in use.)
                    Some(n) if !n.is_empty() && taken.insert(n.to_string()) => {}
                    _ => need.push((e, k)),
                }
            }
        }
        let mut n = 1;
        for (e, k) in need {
            while !taken.insert(format!("d{n}")) {
                n += 1;
            }
            if let Some(Prim::Sketch(s)) = &mut self.entities[e].prim {
                s.info_mut(k).name = format!("d{n}");
            }
        }
    }

    fn book(&self) -> Book {
        let mut by = HashMap::new();
        for (i, p) in self.params.iter().enumerate() {
            by.insert(p.name.clone(), (From::Param(i), p.expr.clone(), if p.number { 0.0 } else { p.unit.max(1e-9) }, p.value));
        }
        for (e, s) in self.sketches() {
            for k in sized(s) {
                let d = s.info(k);
                if !d.name.is_empty() {
                    let c = s.constraints[k];
                    let unit = if c.is_angle() { 0.0 } else if d.unit > 0.0 { d.unit } else { self.units.scale() };
                    by.insert(d.name.clone(), (From::Dim(e, k), if d.driven { String::new() } else { d.expr.clone() }, unit, c.value().unwrap_or(0.0)));
                }
            }
        }
        Book { by, done: HashMap::new() }
    }

    /// What a formula comes to here: mm, or degrees / a plain number when `number`.
    pub fn work_out(&self, text: &str, number: bool) -> Result<f64, String> {
        self.book().work(text, if number { 0.0 } else { self.units.scale() }, &mut vec![])
    }

    /// Add a named size, or change the one with that name.
    pub fn set_param(&mut self, name: &str, expr: &str, number: bool) -> Result<(), String> {
        good_name(name)?;
        let unit = if number { 0.0 } else { self.units.scale() };
        let at = self.params.iter().position(|p| p.name == name);
        if at.is_none() && self.book().by.contains_key(name) {
            return Err(format!("\"{name}\" is a dimension already"));
        }
        let p = Param { name: name.into(), expr: expr.trim().into(), number, value: 0.0, unit, note: at.map(|i| self.params[i].note.clone()).unwrap_or_default() };
        let was = self.params.clone();
        match at {
            Some(i) => self.params[i] = p,
            None => self.params.push(p),
        }
        self.update_formulas().inspect_err(|_| self.params = was)
    }

    /// Change what a name is everywhere it's used.
    pub fn rename_size(&mut self, old: &str, new: &str) -> Result<(), String> {
        if old == new {
            return Ok(());
        }
        good_name(new)?;
        if self.book().by.contains_key(new) {
            return Err(format!("\"{new}\" is already used"));
        }
        let swap = |e: &mut String| {
            if names(e).iter().any(|n| n == old) {
                let mut out = String::new();
                let mut word = String::new();
                for c in e.chars().chain([' ']) {
                    if c.is_alphanumeric() || c == '_' {
                        word.push(c);
                    } else {
                        out.push_str(if word == old { new } else { &word });
                        word.clear();
                        out.push(c);
                    }
                }
                *e = out.trim_end().to_string();
            }
        };
        for p in &mut self.params {
            if p.name == old {
                p.name = new.into();
            }
            swap(&mut p.expr);
        }
        for e in &mut self.entities {
            if !matches!(&e.prim, Some(Prim::Sketch(s)) if s.dims.iter().any(|d| d.name == old || !d.expr.is_empty())) {
                continue;
            }
            if let Some(Prim::Sketch(s)) = &mut e.prim {
                for d in &mut s.dims {
                    if d.name == old {
                        d.name = new.into();
                    }
                    swap(&mut d.expr);
                }
            }
        }
        Ok(())
    }

    /// Work every formula out again and solve the sketches it changes. On an error nothing changes.
    pub fn update_formulas(&mut self) -> Result<(), String> {
        self.name_dims();
        let mut book = self.book();
        let all: Vec<String> = book.by.iter().filter(|b| !b.1.1.is_empty()).map(|b| b.0.clone()).collect();
        let mut params: Vec<(usize, f64)> = vec![];
        let mut dims: Vec<(usize, usize, f64, String)> = vec![];
        for n in all {
            let v = book.value(&n, &mut vec![])?;
            match book.by[&n].0 {
                From::Param(i) => params.push((i, v)),
                From::Dim(e, k) if (v - book.by[&n].3).abs() > 1e-9 => dims.push((e, k, v, n)),
                From::Dim(..) => {}
            }
        }
        let mut solved: Vec<(usize, Sketch)> = vec![];
        dims.sort_by_key(|d| (d.0, d.1));
        for (e, k, v, n) in &dims {
            if *v <= 0.0 && !matches!(book.by[n].0, From::Param(_)) {
                return Err(format!("{n} comes to {}: a size has to be more than zero", v / self.units.scale()));
            }
            if solved.last().is_none_or(|s| s.0 != *e) {
                let Some(Prim::Sketch(s)) = &self.entities[*e].prim else { continue };
                solved.push((*e, s.clone()));
            }
            if let Some((_, s)) = solved.last_mut() {
                s.constraints[*k].set_value(*v);
            }
        }
        for (_, s) in &mut solved {
            if !s.solve(None).converged {
                return Err("a sketch can't take those sizes with its other constraints".into());
            }
        }
        for (i, v) in params {
            self.params[i].value = v;
        }
        for (e, s) in solved {
            let ent = &mut self.entities[e];
            ent.contours = s.contours();
            ent.prim = Some(Prim::Sketch(s));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Units;
    use crate::geom::{Contour, v2};
    use crate::sketch::Constraint;

    fn num(t: &str) -> Result<f64, String> {
        eval(t, 25.4, &mut |n| if n == "width" { Ok(4.0) } else { Err(format!("no {n}")) })
    }

    #[test]
    fn formulas_read_like_people_write_them() {
        for (t, v) in [("2+3*4", 14.0), ("(2+3)*4", 20.0), ("width/2", 2.0), ("#width - 1 1/2", 2.5), ("25.4mm", 1.0), ("1 ft", 12.0), ("2\" + 1/8", 2.125), ("-width + 5", 1.0), ("2^3", 8.0), ("sqrt(16)", 4.0), ("max(1, width)", 4.0), ("sin(30)", 0.5), ("1 1/2 in", 1.5)] {
            assert!((num(t).unwrap_or(f64::NAN) - v).abs() < 1e-9, "{t}: {:?}", num(t));
        }
        for t in ["", "2+", "(2", "2 3", "1/0", "nope", "2$", "foo(1)", "sqrt(0-1)"] {
            assert!(num(t).is_err(), "{t}: {:?}", num(t));
        }
        assert!(eval(&"(".repeat(5000), 1.0, &mut |_| Ok(0.0)).is_err());
        assert!(good_name("bolt_d").is_ok() && good_name("2x").is_err() && good_name("mm").is_err() && good_name("max").is_err() && good_name("a b").is_err());
    }

    #[test]
    fn one_number_resizes_the_part() {
        let mut d = Document { units: Units::Inch, ..Default::default() };
        let mut s = Sketch::from_contours(&[Contour::rect(v2(0.0, 0.0), v2(101.6, 50.8))]);
        s.constraints.extend([Constraint::Length(0, 101.6), Constraint::Length(1, 50.8)]);
        let (w, h) = (s.constraints.len() - 2, s.constraints.len() - 1);
        let c = s.contours();
        let id = d.add_entity(0, c, Some(Prim::Sketch(s)));
        d.set_param("width", "4", false).unwrap();
        d.name_dims();
        let set = |d: &mut Document, k: usize, e: &str| {
            if let Some(Prim::Sketch(s)) = &mut d.entity_mut(id).unwrap().prim {
                s.info_mut(k).expr = e.into();
                s.info_mut(k).unit = 25.4;
            }
        };
        set(&mut d, w, "width");
        set(&mut d, h, "d1/2");
        d.update_formulas().unwrap();
        d.set_param("width", "6", false).unwrap();
        let bb = d.entity(id).unwrap().bbox();
        assert!((bb.w() - 152.4).abs() < 1e-6 && (bb.h() - 76.2).abs() < 1e-6, "{bb:?}");
        // Still inches after the drawing is switched to millimetres.
        d.units = Units::Mm;
        d.set_param("holes", "3", true).unwrap();
        assert!((d.work_out("width / holes", false).unwrap() - 50.8).abs() < 1e-9);
        d.update_formulas().unwrap();
        assert!((d.entity(id).unwrap().bbox().w() - 152.4).abs() < 1e-6);
        // Going round in circles, unknown names and impossible sizes are refused, and nothing moves.
        assert!(d.set_param("width", "d2 * 2", false).unwrap_err().contains("itself"));
        assert!(d.set_param("width", "nothing", false).is_err());
        assert!(d.set_param("width", "0 - 5", false).is_err());
        assert!((d.entity(id).unwrap().bbox().w() - 152.4).abs() < 1e-6);
        d.rename_size("width", "plate_w").unwrap();
        d.set_param("plate_w", "100", false).unwrap();
        assert!((d.entity(id).unwrap().bbox().w() - 100.0).abs() < 1e-6);
        assert!(d.rename_size("plate_w", "holes").is_err());
    }
}
