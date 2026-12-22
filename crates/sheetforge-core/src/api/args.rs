//! What a command's parameters may be. Each command lists its parameters once, and from that list
//! come the schema an assistant reads, the check that refuses anything misspelt, of the wrong kind
//! or out of range, and the values the command gets. So what's documented is what's accepted.

use crate::doc::{Id, Units};
use crate::geom::{V2, v2};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A length in the drawing's units (handed over in mm).
    Len,
    /// A plain number: an angle, a percentage, seconds…
    Num,
    Int,
    Bool,
    Text,
    /// One of these words. "a|b" = b is another word for a.
    Choice(&'static [&'static str]),
    /// One shape.
    Id,
    /// Shapes: a list of ids, or a single one.
    Ids,
    /// `[x, y]` in the drawing's units.
    Point,
    /// `[x, y]` in picture pixels.
    Pixel,
    Points,
    Pixels,
    Names,
    Ints,
    /// `{name: number}` with names only the command knows.
    Numbers,
    /// A list of objects with these fields.
    Items(&'static [Param]),
    /// A list of input events for the app's window (checked by the app).
    Events,
    /// Either of two kinds.
    Either(&'static Kind, &'static Kind),
}

#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub about: &'static str,
    pub kind: Kind,
    pub required: bool,
    /// Lowest value, and whether that value itself is allowed.
    min: Option<(f64, bool)>,
    max: Option<f64>,
}

pub const fn param(name: &'static str, kind: Kind, about: &'static str) -> Param {
    Param { name, about, kind, required: false, min: None, max: None }
}
pub const fn len(name: &'static str, about: &'static str) -> Param {
    param(name, Kind::Len, about)
}
/// A size: a length above zero.
pub const fn size(name: &'static str, about: &'static str) -> Param {
    len(name, about).above(0.0)
}
/// A length that may be zero but not negative.
pub const fn gap(name: &'static str, about: &'static str) -> Param {
    len(name, about).at_least(0.0)
}
pub const fn num(name: &'static str, about: &'static str) -> Param {
    param(name, Kind::Num, about)
}
pub const fn int(name: &'static str, about: &'static str) -> Param {
    param(name, Kind::Int, about).at_least(0.0)
}
pub const fn flag(name: &'static str, about: &'static str) -> Param {
    param(name, Kind::Bool, about)
}
pub const fn text(name: &'static str, about: &'static str) -> Param {
    param(name, Kind::Text, about)
}
pub const fn choice(name: &'static str, options: &'static [&'static str], about: &'static str) -> Param {
    param(name, Kind::Choice(options), about)
}
pub const fn ids(about: &'static str) -> Param {
    param("ids", Kind::Ids, about)
}

impl Param {
    pub const fn required(mut self) -> Param {
        self.required = true;
        self
    }
    pub const fn above(mut self, v: f64) -> Param {
        self.min = Some((v, false));
        self
    }
    pub const fn at_least(mut self, v: f64) -> Param {
        self.min = Some((v, true));
        self
    }
    pub const fn at_most(mut self, v: f64) -> Param {
        self.max = Some(v);
        self
    }

    fn schema(&self) -> Value {
        let mut s = kind_schema(&self.kind);
        if let Some((v, inclusive)) = self.min {
            s[if inclusive { "minimum" } else { "exclusiveMinimum" }] = json!(v);
        }
        if let Some(v) = self.max {
            s["maximum"] = json!(v);
        }
        if !self.about.is_empty() {
            s["description"] = json!(self.about);
        }
        s
    }

    fn check(&self, v: &Value) -> Result<(), String> {
        check_kind(&self.kind, v).map_err(|e| format!("{} {e}", self.name))?;
        if let Some(x) = v.as_f64() {
            if let Some((lo, inclusive)) = self.min
                && (x < lo || (x == lo && !inclusive))
            {
                return Err(format!("{} must be {} {lo} (got {x})", self.name, if inclusive { "at least" } else { "more than" }));
            }
            if let Some(hi) = self.max
                && x > hi
            {
                return Err(format!("{} can be at most {hi} (got {x})", self.name));
            }
        }
        Ok(())
    }
}

fn names(options: &str) -> impl Iterator<Item = &str> {
    options.split('|')
}

fn kind_schema(k: &Kind) -> Value {
    let list = |items: Value| json!({"type": "array", "items": items});
    let pair = || json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2});
    match k {
        Kind::Len | Kind::Num => json!({"type": "number"}),
        Kind::Int | Kind::Id => json!({"type": "integer"}),
        Kind::Bool => json!({"type": "boolean"}),
        Kind::Text => json!({"type": "string"}),
        Kind::Choice(o) => json!({"type": "string", "enum": o.iter().filter_map(|x| names(x).next()).collect::<Vec<_>>()}),
        Kind::Ids | Kind::Ints => list(json!({"type": "integer"})),
        Kind::Point | Kind::Pixel => pair(),
        Kind::Points | Kind::Pixels => list(pair()),
        Kind::Names => list(json!({"type": "string"})),
        Kind::Numbers => json!({"type": "object", "additionalProperties": {"type": "number"}}),
        Kind::Items(fields) => list(schema(fields)),
        Kind::Events => list(json!({"type": "object"})),
        Kind::Either(a, b) => json!({"anyOf": [kind_schema(a), kind_schema(b)]}),
    }
}

/// JSON schema for an object with these parameters.
pub fn schema(params: &[Param]) -> Value {
    let mut props = Map::new();
    for p in params {
        props.insert(p.name.into(), p.schema());
    }
    let required: Vec<&str> = params.iter().filter(|p| p.required).map(|p| p.name).collect();
    json!({"type": "object", "properties": props, "required": required, "additionalProperties": false})
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite() && x.abs() < 1e9)
}

/// A whole number (3 or 3.0).
fn whole(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 9e15).map(|f| f as u64))
}

fn pair(v: &Value) -> Option<V2> {
    match v.as_array()?.as_slice() {
        [x, y] => Some(v2(number(x)?, number(y)?)),
        _ => None,
    }
}

fn check_kind(k: &Kind, v: &Value) -> Result<(), String> {
    let short = || {
        let s = v.to_string();
        if s.chars().count() > 60 { format!("{}…", s.chars().take(60).collect::<String>()) } else { s }
    };
    let list = |what: &str, ok: &dyn Fn(&Value) -> bool| match v.as_array() {
        Some(a) if a.iter().all(ok) => Ok(()),
        _ => Err(format!("must be a list of {what} (got {})", short())),
    };
    let one = |what: &str, ok: bool| if ok { Ok(()) } else { Err(format!("must be {what} (got {})", short())) };
    match k {
        Kind::Len | Kind::Num => one("a number", number(v).is_some()),
        Kind::Int => one("a whole number", whole(v).is_some()),
        Kind::Id => one("a shape id", whole(v).is_some()),
        Kind::Bool => one("true or false", v.is_boolean()),
        Kind::Text => one("text", v.is_string()),
        Kind::Choice(o) => match v.as_str() {
            Some(s) if pick(o, s).is_some() => Ok(()),
            _ => Err(format!("must be one of {} (got {})", o.iter().filter_map(|x| names(x).next()).collect::<Vec<_>>().join(", "), short())),
        },
        Kind::Ids if v.is_number() => one("shape ids", whole(v).is_some()),
        Kind::Ids => list("shape ids", &|x| whole(x).is_some()),
        Kind::Ints => list("whole numbers", &|x| whole(x).is_some()),
        Kind::Point | Kind::Pixel => one("a point [x, y]", pair(v).is_some()),
        Kind::Points | Kind::Pixels => list("points [[x, y], …]", &|x| pair(x).is_some()),
        Kind::Names => list("names", &Value::is_string),
        Kind::Numbers => one("an object of name: number", v.as_object().is_some_and(|o| o.values().all(|x| number(x).is_some()))),
        Kind::Items(fields) => {
            let a = v.as_array().ok_or_else(|| format!("must be a list (got {})", short()))?;
            a.iter().enumerate().try_for_each(|(i, x)| check(fields, x).map_err(|e| format!("[{i}]: {e}")))
        }
        Kind::Events => list("events", &Value::is_object),
        Kind::Either(a, b) => check_kind(a, v).or_else(|e| check_kind(b, v).map_err(|e2| format!("{e}, or {e2}"))),
    }
}

/// The option `s` means, by its first name.
fn pick(options: &'static [&'static str], s: &str) -> Option<&'static str> {
    options.iter().find(|o| names(o).any(|n| n.eq_ignore_ascii_case(s.trim()))).and_then(|o| names(o).next())
}

/// Is `v` an object with nothing in it but these parameters, each as it should be?
pub fn check(params: &[Param], v: &Value) -> Result<(), String> {
    let empty = Map::new();
    let o = match v {
        Value::Null => &empty,
        Value::Object(o) => o,
        _ => return Err("parameters must be an object".into()),
    };
    for (k, v) in o {
        let Some(p) = params.iter().find(|p| p.name == k) else {
            let close = params.iter().map(|p| (distance(p.name, k), p.name)).min().filter(|(d, _)| *d <= 1 + k.len() / 4);
            let list = params.iter().map(|p| p.name).collect::<Vec<_>>().join(", ");
            return Err(match close {
                Some((_, n)) => format!("there is no parameter \"{k}\": did you mean \"{n}\"?"),
                None if list.is_empty() => format!("there is no parameter \"{k}\": this takes none"),
                None => format!("there is no parameter \"{k}\". It takes: {list}"),
            });
        };
        // null = not given.
        if !v.is_null() {
            p.check(v)?;
        }
    }
    match params.iter().find(|p| p.required && o.get(p.name).is_none_or(Value::is_null)) {
        Some(p) => Err(format!("missing {}{}", p.name, if p.about.is_empty() { String::new() } else { format!(" ({})", p.about) })),
        None => Ok(()),
    }
}

/// How many letters apart two names are (added, dropped, changed, or two swapped).
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.to_lowercase().chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        d[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let same = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + same);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// The checked parameters of one call. Lengths and points come out in mm.
#[derive(Clone, Copy)]
pub struct Args<'a> {
    v: &'a Value,
    units: Units,
}

impl<'a> Args<'a> {
    pub fn new(v: &'a Value, units: Units) -> Args<'a> {
        Args { v, units }
    }
    /// The same parameters with lengths in other units.
    pub fn in_units(self, units: Units) -> Args<'a> {
        Args { units, ..self }
    }
    fn get(&self, k: &str) -> Option<&'a Value> {
        self.v.get(k).filter(|v| !v.is_null())
    }
    pub fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    pub fn len(&self, k: &str) -> Option<f64> {
        self.num(k).map(|x| self.units.to_mm(x))
    }
    pub fn num(&self, k: &str) -> Option<f64> {
        self.get(k).and_then(number)
    }
    pub fn int(&self, k: &str) -> Option<usize> {
        self.get(k).and_then(whole).map(|x| x as usize)
    }
    pub fn flag(&self, k: &str) -> Option<bool> {
        self.get(k).and_then(Value::as_bool)
    }
    /// A flag that's off unless it's given as true.
    pub fn on(&self, k: &str) -> bool {
        self.flag(k).unwrap_or(false)
    }
    pub fn text(&self, k: &str) -> Option<&'a str> {
        self.get(k).and_then(Value::as_str)
    }
    /// The option chosen, lower case or not and by any of its names, as `options` spells it.
    pub fn choice(&self, k: &str, options: &'static [&'static str]) -> Option<&'static str> {
        self.text(k).and_then(|s| pick(options, s))
    }
    pub fn point(&self, k: &str) -> Option<V2> {
        self.get(k).and_then(pair).map(|p| v2(self.units.to_mm(p.x), self.units.to_mm(p.y)))
    }
    pub fn points(&self, k: &str) -> Option<Vec<V2>> {
        self.pixels(k).map(|v| v.into_iter().map(|p| v2(self.units.to_mm(p.x), self.units.to_mm(p.y))).collect())
    }
    pub fn pixels(&self, k: &str) -> Option<Vec<V2>> {
        self.get(k)?.as_array().map(|a| a.iter().filter_map(pair).collect())
    }
    /// Two lengths that make a point together.
    pub fn xy(&self, x: &str, y: &str) -> V2 {
        v2(self.len(x).unwrap_or(0.0), self.len(y).unwrap_or(0.0))
    }
    pub fn id(&self, k: &str) -> Option<Id> {
        self.get(k).and_then(whole)
    }
    pub fn ids(&self) -> Option<Vec<Id>> {
        let v = self.get("ids")?;
        match v.as_array() {
            Some(a) => Some(a.iter().filter_map(whole).collect()),
            None => whole(v).map(|x| vec![x]),
        }
    }
    pub fn names(&self, k: &str) -> Option<Vec<&'a str>> {
        self.get(k)?.as_array().map(|a| a.iter().filter_map(Value::as_str).collect())
    }
    pub fn ints(&self, k: &str) -> Vec<usize> {
        self.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(whole).map(|x| x as usize).collect()).unwrap_or_default()
    }
    pub fn numbers(&self, k: &str) -> Vec<(&'a str, f64)> {
        self.get(k).and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| Some((k.as_str(), number(v)?))).collect()).unwrap_or_default()
    }
    pub fn items(&self, k: &str) -> Option<Vec<Args<'a>>> {
        self.get(k)?.as_array().map(|a| a.iter().map(|v| Args::new(v, self.units)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &[Param] = &[size("width", "how wide").required(), choice("side", &["left", "online|on_line|on"], ""), int("cols", "").at_most(9.0), param("start", Kind::Either(&Kind::Bool, &Kind::Point), ""), param("rules", Kind::Items(&[size("limit", "").required()]), "")];

    #[test]
    fn says_what_is_wrong() {
        let err = |v: Value| check(P, &v).unwrap_err();
        assert!(check(P, &json!({"width": 1, "side": "ON_LINE", "cols": 3.0, "start": false, "rules": [{"limit": 2}], "x": null})).is_err_and(|e| e.contains("\"x\"")));
        assert!(check(P, &json!({"width": 1, "side": "ON_LINE", "cols": 3.0, "start": [1, 2], "rules": [{"limit": 2}]})).is_ok());
        assert!(err(json!({})).contains("missing width (how wide)"));
        assert!(err(json!({"wdith": 1})).contains("did you mean \"width\""));
        assert!(err(json!({"width": 1, "colour": 1})).contains("It takes: width, side"));
        assert!(err(json!({"width": 0})).contains("more than 0"));
        assert!(err(json!({"width": "3"})).contains("must be a number"));
        assert!(err(json!({"width": 1, "side": "right"})).contains("one of left, online"));
        assert!(err(json!({"width": 1, "cols": 2.5})).contains("whole number"));
        assert!(err(json!({"width": 1, "cols": 10})).contains("at most 9"));
        assert!(err(json!({"width": 1, "start": "no"})).contains("true or false"));
        assert!(err(json!({"width": 1, "rules": [{"limit": 2}, {"limt": 2}]})).contains("rules [1]: there is no parameter \"limt\": did you mean \"limit\"?"));
        let v = json!({"width": 2, "side": "on"});
        let a = Args::new(&v, Units::Inch);
        assert_eq!((a.len("width"), a.choice("side", &["left", "online|on_line|on"])), (Some(50.8), Some("online")));
    }
}
