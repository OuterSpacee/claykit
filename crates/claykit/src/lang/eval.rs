//! Evaluator: statements to a [`Model`].

use super::parse::{Arg, BinOp, Expr, ExprK, Pos, Stmt, StmtK};
use super::value::{Profile, Shape, UserFn, Value};
use super::{AssertResult, Error, Model, Part, Unit};
use crate::boolean::{boolean, union_all, BoolOp};
use crate::math::{m, Xform, V3};
use crate::mesh::Mesh;
use crate::poly2d::{self, P2};
use crate::sdf::Field;
use crate::util::{fmt_num, map, FxHashMap};
use std::rc::Rc;

/// Access to the outside world for `import(...)`. The core library itself
/// performs no I/O.
pub trait Host {
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String>;
}

/// Host that refuses all file access.
pub struct NoHost;

impl Host for NoHost {
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        Err(format!("cannot read `{}`: file access is disabled", path))
    }
}

/// Outcome of a run: the model or the first error, plus everything printed.
pub struct Run {
    pub result: Result<Model, Error>,
    pub prints: Vec<String>,
}

/// Evaluate a script.
pub fn run(src: &str, host: &dyn Host) -> Run {
    let prog = match super::lex::lex(src).and_then(|t| super::parse::parse(&t, src)) {
        Ok(p) => p,
        Err(e) => return Run { result: Err(e), prints: Vec::new() },
    };
    eval_program(&prog, host, false)
}

/// Evaluate a model given as a JSON operation graph.
pub fn run_json(src: &str, host: &dyn Host) -> Run {
    match super::graph::to_program(src) {
        Ok(p) => eval_program(&p, host, true),
        Err(e) => Run { result: Err(e), prints: Vec::new() },
    }
}

pub fn eval_program(prog: &[Stmt], host: &dyn Host, json: bool) -> Run {
    let mut ev = Ev {
        host,
        unit: Unit::Mm,
        seg: None,
        res: None,
        simplify: true,
        globals: map(),
        def_line: map(),
        locals: Vec::new(),
        parts: Vec::new(),
        prints: Vec::new(),
        asserts: Vec::new(),
        failures: Vec::new(),
        warnings: Vec::new(),
        depth: 0,
        geometry_seen: false,
    };
    let mut res = ev.program(prog);
    if let Err(e) = &mut res {
        e.json = json;
    }
    let prints = std::mem::take(&mut ev.prints);
    let result = res.map(|model| Model { prints: prints.clone(), ..model });
    Run { result, prints }
}

const PALETTE: [[f32; 3]; 6] = [[0.40, 0.58, 0.78], [0.90, 0.56, 0.28], [0.47, 0.70, 0.42], [0.70, 0.50, 0.75], [0.88, 0.76, 0.32], [0.45, 0.70, 0.70]];

pub(crate) struct Ev<'h> {
    host: &'h dyn Host,
    unit: Unit,
    seg: Option<usize>,
    res: Option<f64>,
    /// Simplify organic meshes within an error bound (`set simplify = false` turns it off).
    simplify: bool,
    globals: FxHashMap<String, Value>,
    def_line: FxHashMap<String, u32>,
    locals: Vec<FxHashMap<String, Value>>,
    parts: Vec<(String, Value, u32)>,
    prints: Vec<String>,
    asserts: Vec<AssertResult>,
    failures: Vec<String>,
    warnings: Vec<String>,
    depth: usize,
    geometry_seen: bool,
}

/// Bound arguments of a call.
pub(crate) struct Args {
    vals: Vec<Option<(Value, Pos)>>,
    names: &'static [&'static str],
    fname: String,
    pos: Pos,
}

impl Args {
    fn get(&self, n: &str) -> Option<&(Value, Pos)> {
        let i = self.names.iter().position(|x| *x == n)?;
        self.vals[i].as_ref()
    }
    fn has(&self, n: &str) -> bool {
        self.get(n).is_some()
    }
    fn missing(&self, n: &str) -> Error {
        Error::pos(self.pos, format!("{}(): missing argument `{}`", self.fname, n)).hint(format!("call it as {}({})", self.fname, self.names.join(", ")))
    }
    fn num(&self, n: &str) -> Result<f64, Error> {
        match self.get(n) {
            Some((Value::Num(v), _)) => Ok(*v),
            Some((v, p)) => Err(Error::pos(*p, format!("{}(): `{}` must be a number, got {}", self.fname, n, v.type_name()))),
            None => Err(self.missing(n)),
        }
    }
    fn num_or(&self, n: &str, d: f64) -> Result<f64, Error> {
        if self.has(n) {
            self.num(n)
        } else {
            Ok(d)
        }
    }
    fn pos_num(&self, n: &str) -> Result<f64, Error> {
        let v = self.num(n)?;
        if !(v > 0.0) || !v.is_finite() {
            let p = self.get(n).map(|x| x.1).unwrap_or(self.pos);
            return Err(Error::pos(p, format!("{}(): `{}` must be greater than 0, got {}", self.fname, n, fmt_num(v))));
        }
        Ok(v)
    }
    fn int(&self, n: &str, lo: i64, hi: i64) -> Result<usize, Error> {
        let v = self.num(n)?;
        let p = self.get(n).map(|x| x.1).unwrap_or(self.pos);
        if v.fract() != 0.0 || (v as i64) < lo || (v as i64) > hi {
            return Err(Error::pos(p, format!("{}(): `{}` must be a whole number from {} to {}, got {}", self.fname, n, lo, hi, fmt_num(v))));
        }
        Ok(v as usize)
    }
    fn bool_or(&self, n: &str, d: bool) -> Result<bool, Error> {
        match self.get(n) {
            Some((Value::Bool(b), _)) => Ok(*b),
            Some((v, p)) => Err(Error::pos(*p, format!("{}(): `{}` must be true or false, got {}", self.fname, n, v.type_name()))),
            None => Ok(d),
        }
    }
    fn str_or(&self, n: &str, d: &str) -> Result<String, Error> {
        match self.get(n) {
            Some((Value::Str(s), _)) => Ok(s.to_string()),
            Some((v, p)) => Err(Error::pos(*p, format!("{}(): `{}` must be a string, got {}", self.fname, n, v.type_name()))),
            None => Ok(d.to_string()),
        }
    }
    fn vec3(&self, n: &str) -> Result<V3, Error> {
        match self.get(n) {
            Some((v, p)) => v.as_vec3().ok_or_else(|| Error::pos(*p, format!("{}(): `{}` must be a vector [x, y, z], got {}", self.fname, n, v.type_name()))),
            None => Err(self.missing(n)),
        }
    }
    fn val(&self, n: &str) -> Result<&Value, Error> {
        self.get(n).map(|x| &x.0).ok_or_else(|| self.missing(n))
    }
    fn at(&self, n: &str) -> Pos {
        self.get(n).map(|x| x.1).unwrap_or(self.pos)
    }
}

fn suggest<'a>(name: &str, cands: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for c in cands {
        let d = edit_distance(name, c);
        let lim = if name.len() <= 3 { 1 } else { 2 };
        if d <= lim && best.is_none_or(|b| d < b.0) {
            best = Some((d, c));
        }
    }
    best.map(|b| b.1.to_string())
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let c = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Builtin functions and their parameter names (positional order).
pub const FUNCS: &[(&str, &[&str])] = &[
    ("box", &["x", "y", "z", "size", "center"]),
    ("cube", &["s", "center"]),
    ("cyl", &["r", "h", "d", "seg", "center"]),
    ("cone", &["r1", "r2", "h", "seg", "center"]),
    ("sphere", &["r", "d", "seg"]),
    ("torus", &["R", "r", "seg"]),
    ("text", &["s", "size", "h", "width", "seg"]),
    ("extrude", &["profile", "h", "center"]),
    ("revolve", &["profile", "angle", "seg"]),
    ("sweep", &["profile", "path"]),
    ("loft", &["profiles", "z"]),
    ("rect", &["w", "h", "center"]),
    ("circle", &["r", "d", "seg"]),
    ("ngon", &["n", "r"]),
    ("polygon", &["points"]),
    ("ball", &["r"]),
    ("ellipsoid", &["rx", "ry", "rz"]),
    ("capsule", &["a", "b", "r"]),
    ("tube", &["points", "r"]),
    ("blend", &["items", "k"]),
    ("union", &["items"]),
    ("difference", &["a", "items"]),
    ("intersection", &["items"]),
    ("import", &["path"]),
    ("volume", &["s"]),
    ("area", &["s"]),
    ("bbox", &["s"]),
    ("clearance", &["a", "b"]),
    ("overlap", &["a", "b"]),
    ("section", &["s", "x", "y", "z"]),
    ("sin", &["deg"]),
    ("cos", &["deg"]),
    ("tan", &["deg"]),
    ("asin", &["x"]),
    ("acos", &["x"]),
    ("atan", &["x"]),
    ("atan2", &["y", "x"]),
    ("sqrt", &["x"]),
    ("abs", &["x"]),
    ("floor", &["x"]),
    ("ceil", &["x"]),
    ("round", &["x"]),
    ("pow", &["x", "y"]),
    ("exp", &["x"]),
    ("ln", &["x"]),
    ("log10", &["x"]),
    ("min", &["a", "b", "c", "d"]),
    ("max", &["a", "b", "c", "d"]),
    ("clamp", &["x", "lo", "hi"]),
    ("lerp", &["a", "b", "t"]),
    ("count", &["list"]),
    ("flat", &["lists"]),
    ("sum", &["list"]),
    ("range", &["a", "b", "step"]),
    ("linspace", &["a", "b", "n"]),
    ("norm", &["v"]),
    ("dot", &["a", "b"]),
    ("cross", &["a", "b"]),
    ("normalize", &["v"]),
    ("random", &["seed", "n"]),
    ("str", &["x"]),
];

/// Methods available on solids (and mostly on organic shapes and profiles).
pub const METHODS: &[(&str, &[&str])] = &[
    ("move", &["x", "y", "z", "v"]),
    ("rotate", &["x", "y", "z", "axis", "angle", "about"]),
    ("scale", &["x", "y", "z", "s"]),
    ("mirror", &["axis", "about"]),
    ("color", &["c"]),
    ("on", &["target", "x", "y"]),
    ("center", &["x", "y", "z"]),
    ("linear", &["n", "step", "x", "y", "z"]),
    ("radial", &["n", "angle"]),
    ("grid", &["nx", "ny", "dx", "dy"]),
    ("at", &["points"]),
    ("chamfer", &["d", "edges"]),
    ("fillet", &["r", "edges", "seg"]),
    ("shell", &["t", "open", "res"]),
    ("remesh", &["res"]),
    ("decimate", &["ratio", "tris"]),
    ("repair", &[]),
    ("mesh", &["res"]),
    ("offset", &["d"]),
];

const COLORS: &[(&str, [f32; 3])] = &[
    ("red", [0.85, 0.22, 0.20]),
    ("orange", [0.95, 0.55, 0.20]),
    ("yellow", [0.95, 0.85, 0.25]),
    ("green", [0.35, 0.68, 0.35]),
    ("teal", [0.25, 0.62, 0.62]),
    ("blue", [0.25, 0.45, 0.85]),
    ("steelblue", [0.27, 0.51, 0.71]),
    ("purple", [0.55, 0.35, 0.70]),
    ("pink", [0.92, 0.55, 0.70]),
    ("brown", [0.55, 0.38, 0.24]),
    ("white", [0.95, 0.95, 0.95]),
    ("grey", [0.60, 0.60, 0.62]),
    ("gray", [0.60, 0.60, 0.62]),
    ("black", [0.12, 0.12, 0.13]),
    ("gold", [0.85, 0.68, 0.30]),
    ("silver", [0.78, 0.79, 0.80]),
    ("skin", [0.92, 0.74, 0.62]),
    ("wood", [0.72, 0.53, 0.33]),
    ("clay", [0.80, 0.52, 0.40]),
];

pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    if let Some(h) = s.strip_prefix('#') {
        if h.len() == 6 {
            let v = u32::from_str_radix(h, 16).ok()?;
            return Some([((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0]);
        }
        return None;
    }
    COLORS.iter().find(|c| c.0 == s).map(|c| c.1)
}

fn length_factor(unit: &str) -> Option<f64> {
    match unit {
        "mm" => Some(1.0),
        "cm" => Some(10.0),
        "m" => Some(1000.0),
        "in" => Some(25.4),
        "ft" => Some(304.8),
        "um" => Some(0.001),
        _ => None,
    }
}

impl<'h> Ev<'h> {
    fn program(&mut self, prog: &[Stmt]) -> Result<Model, Error> {
        let mut i = 0;
        while i < prog.len() {
            let n = self.cut_run(prog, i)?;
            if n > 0 {
                i += n;
                continue;
            }
            self.stmt(&prog[i])?;
            i += 1;
        }
        if !self.failures.is_empty() {
            let n = self.failures.len();
            let first = self.asserts.iter().find(|a| !a.passed).map(|a| a.line).unwrap_or(1);
            let mut e = Error::at(first, 1, format!("{} assertion{} failed", n, if n == 1 { "" } else { "s" }));
            for f in &self.failures {
                for l in f.lines() {
                    e.notes.push(l.to_string());
                }
            }
            return Err(e);
        }
        let mut parts = Vec::new();
        let mut lines = Vec::new();
        for (k, (name, v, line)) in std::mem::take(&mut self.parts).into_iter().enumerate() {
            lines.push(line);
            let p = Pos { line, col: 1, len: 1 };
            let sh = self.as_solid(&v, p, &name)?;
            let r = sh.mesh.report();
            if !r.is_solid() {
                return Err(Error::pos(p, format!("part `{}` is not a valid closed solid: {}", name, r.problems()))
                    .part(&name)
                    .hint("repair imported meshes with .repair() or rebuild the part from primitives"));
            }
            let color = sh.color.unwrap_or(PALETTE[k % PALETTE.len()]);
            parts.push(Part { name, mesh: (*sh.mesh).clone(), color });
        }
        let assembly = super::assembly::check(&parts, &lines, self.unit.name());
        let mut warnings = std::mem::take(&mut self.warnings);
        warnings.extend(assembly.iter().map(|(l, m)| format!("line {}: {}", l, m)));
        Ok(Model { unit: self.unit, parts, prints: Vec::new(), asserts: std::mem::take(&mut self.asserts), warnings, assembly })
    }

    /// Consecutive cuts of one solid (`x = x - a`, `x = x - b`, ...) are
    /// applied as a single difference with all the cutters: the same solid
    /// (up to rounding to the boolean grid) at a fraction of the cost, since
    /// every boolean touches the whole mesh. If the batched cut fails, the
    /// statements run one by one so that the error points at the right line.
    /// Returns the number of statements handled (0 = not a run).
    fn cut_run(&mut self, prog: &[Stmt], i: usize) -> Result<usize, Error> {
        let cut_of = |s: &Stmt| -> Option<(String, Expr)> {
            if let StmtK::Assign(n, e) = &s.k {
                if let ExprK::Bin(BinOp::Sub, l, r) = &e.k {
                    if matches!(&l.k, ExprK::Var(v) if v == n) {
                        return Some((n.clone(), (**r).clone()));
                    }
                }
            }
            None
        };
        let Some((name, _)) = cut_of(&prog[i]) else { return Ok(0) };
        if !matches!(self.globals.get(&name), Some(Value::Solid(_))) {
            return Ok(0);
        }
        let mut end = i;
        while end < prog.len() {
            match cut_of(&prog[end]) {
                Some((n, r)) if n == name && !self.mentions(&r, &name, 0) => end += 1,
                _ => break,
            }
        }
        if end - i < 2 {
            return Ok(0);
        }
        self.geometry_seen = true;
        let mut cutters = Vec::new();
        for s in &prog[i..end] {
            let (_, r) = cut_of(s).unwrap();
            let v = self.expr(&r)?;
            match v {
                Value::Solid(_) | Value::Field(_) => cutters.push(v),
                Value::List(l) if !l.is_empty() && l.iter().all(|x| matches!(x, Value::Solid(_) | Value::Field(_))) => cutters.extend(l.iter().cloned()),
                // Anything else: let the normal path report it.
                _ => return Ok(0),
            }
        }
        let first = prog[i].pos;
        let cur = self.globals[&name].clone();
        let batched =
            self.as_solid(&Value::List(Rc::new(cutters)), first, "cutters").and_then(|c| self.boolean_vals(BoolOp::Difference, cur, Value::Solid(c), first));
        match batched {
            Ok(v) => {
                let v = self.label(v, &name);
                if let Some(p) = self.parts.iter_mut().find(|p| p.0 == name) {
                    p.1 = v.clone();
                }
                self.globals.insert(name, v);
                Ok(end - i)
            }
            Err(_) => {
                for s in &prog[i..end] {
                    self.stmt(s)?;
                }
                Ok(end - i)
            }
        }
    }

    /// Does `e` (or a user function it calls) refer to the global `name`?
    fn mentions(&self, e: &Expr, name: &str, depth: usize) -> bool {
        if depth > 32 {
            return true;
        }
        let any = |es: &mut dyn Iterator<Item = &Expr>| {
            for x in es {
                if self.mentions(x, name, depth) {
                    return true;
                }
            }
            false
        };
        match &e.k {
            ExprK::Var(v) => v == name,
            ExprK::Num(..) | ExprK::Str(_) | ExprK::Bool(_) => false,
            ExprK::List(xs) => any(&mut xs.iter()),
            ExprK::Comp(gens, cond, body) => {
                gens.iter().any(|g| self.mentions(&g.1, name, depth))
                    || cond.as_ref().is_some_and(|c| self.mentions(c, name, depth))
                    || self.mentions(body, name, depth)
            }
            ExprK::Neg(a) | ExprK::Not(a) | ExprK::Prop(a, _) => self.mentions(a, name, depth),
            ExprK::Bin(_, a, b) | ExprK::Index(a, b) => self.mentions(a, name, depth) || self.mentions(b, name, depth),
            ExprK::If(a, b, c) => self.mentions(a, name, depth) || self.mentions(b, name, depth) || self.mentions(c, name, depth),
            ExprK::Call(f, args) => {
                let in_fn = match self.globals.get(f) {
                    Some(Value::Func(u)) => {
                        self.mentions(&u.body, name, depth + 1)
                            || u.params.iter().any(|p| p.default.as_ref().is_some_and(|d| self.mentions(d, name, depth + 1)))
                    }
                    _ => false,
                };
                in_fn || any(&mut args.iter().map(|a| &a.value))
            }
            ExprK::Method(r, _, args) => self.mentions(r, name, depth) || any(&mut args.iter().map(|a| &a.value)),
        }
    }

    fn check_new_name(&self, name: &str, p: Pos) -> Result<(), Error> {
        if matches!(name, "pi" | "tau") {
            return Err(Error::pos(p, format!("`{}` is a built-in constant and cannot be redefined", name)).hint("choose another name"));
        }
        if let Some(l) = self.def_line.get(name) {
            return Err(
                Error::pos(p, format!("`{}` is already defined on line {}", name, l)).hint(format!("use `{} = ...` to change it, or choose a new name", name))
            );
        }
        Ok(())
    }

    fn label(&self, v: Value, name: &str) -> Value {
        match v {
            Value::Solid(s) if s.label.starts_with('<') => Value::Solid(Rc::new(Shape { label: name.into(), ..(*s).clone() })),
            other => other,
        }
    }

    fn stmt(&mut self, s: &Stmt) -> Result<(), Error> {
        match &s.k {
            StmtK::Units(u) => {
                if self.geometry_seen {
                    return Err(Error::pos(s.pos, "`units` must come before any other statement").hint("move `units` to the top of the script"));
                }
                self.unit = Unit::parse(u).ok_or_else(|| Error::pos(s.pos, format!("unknown unit `{}`", u)).hint("use mm, cm, m or in"))?;
            }
            StmtK::Set(n, e) => {
                let v = self.expr(e)?;
                match (n.as_str(), v) {
                    ("seg", Value::Num(x)) if x.fract() == 0.0 && (3.0..=1024.0).contains(&x) => self.seg = Some(x as usize),
                    ("res", Value::Num(x)) if x > 0.0 && x.is_finite() => self.res = Some(x),
                    ("simplify", Value::Bool(b)) => self.simplify = b,
                    ("simplify", _) => return Err(Error::pos(e.pos, "`simplify` must be true or false")),
                    ("seg", _) => return Err(Error::pos(e.pos, "`seg` must be a whole number from 3 to 1024")),
                    ("res", _) => return Err(Error::pos(e.pos, "`res` must be a positive number")),
                    _ => {
                        return Err(Error::pos(s.pos, format!("unknown setting `{}`", n))
                            .hint("settings are `seg` (segments per circle), `res` (organic mesh resolution) and `simplify` (true/false)"));
                    }
                }
            }
            StmtK::Let(n, e) | StmtK::Part(n, e) => {
                self.geometry_seen = true;
                // `part x = ...` may promote an existing `let x` to an output part.
                let promote = matches!(s.k, StmtK::Part(..)) && self.globals.contains_key(n) && !self.parts.iter().any(|p| &p.0 == n);
                if !promote {
                    self.check_new_name(n, s.pos)?;
                }
                let v = self.expr(e)?;
                let v = self.label(v, n);
                if matches!(s.k, StmtK::Part(..)) {
                    if !matches!(v, Value::Solid(_) | Value::Field(_) | Value::List(_)) {
                        return Err(
                            Error::pos(e.pos, format!("part `{}` must be a solid, got {}", n, v.type_name())).hint("use `let` for numbers and other values")
                        );
                    }
                    self.parts.push((n.clone(), v.clone(), s.pos.line));
                }
                self.globals.insert(n.clone(), v);
                self.def_line.insert(n.clone(), s.pos.line);
            }
            StmtK::Assign(n, e) => {
                self.geometry_seen = true;
                if !self.globals.contains_key(n) {
                    let mut err =
                        Error::pos(s.pos, format!("`{}` is not defined yet", n)).hint(format!("define it first with `let {} = ...` or `part {} = ...`", n, n));
                    if let Some(sg) = suggest(n, self.globals.keys().map(|k| k.as_str())) {
                        err = err.hint(format!("did you mean `{}`?", sg));
                    }
                    return Err(err);
                }
                let v = self.expr(e)?;
                let v = self.label(v, n);
                if let Some(p) = self.parts.iter_mut().find(|p| &p.0 == n) {
                    p.1 = v.clone();
                }
                self.globals.insert(n.clone(), v);
            }
            StmtK::Fn(n, params, body) => {
                self.geometry_seen = true;
                self.check_new_name(n, s.pos)?;
                if FUNCS.iter().any(|f| f.0 == n) {
                    return Err(Error::pos(s.pos, format!("`{}` is a built-in function", n)).hint("choose another name"));
                }
                self.globals.insert(n.clone(), Value::Func(Rc::new(UserFn { name: n.clone(), params: params.clone(), body: body.clone() })));
                self.def_line.insert(n.clone(), s.pos.line);
            }
            StmtK::Assert(e, msg) => self.assert(s, e, msg.as_ref())?,
            StmtK::Print(es) => {
                let mut out = Vec::new();
                for e in es {
                    out.push(self.expr(e)?.show());
                }
                self.prints.push(out.join(" "));
            }
            StmtK::Expr(e) => {
                // A shape on its own line is never an output: it is almost
                // always a modification meant for an existing part.
                if let Some(err) = bare_shape_error(e, &s.text) {
                    return Err(err);
                }
                let v = self.expr(e)?;
                match &v {
                    Value::Solid(_) | Value::Field(_) | Value::Profile(_) => return Err(unused_shape(e.pos)),
                    Value::List(l) if !l.is_empty() && l.iter().all(|x| matches!(x, Value::Solid(_) | Value::Field(_))) => return Err(unused_shape(e.pos)),
                    _ => self.prints.push(format!("{} = {}", s.text, v.show())),
                }
            }
        }
        Ok(())
    }

    fn assert(&mut self, s: &Stmt, e: &Expr, msg: Option<&Expr>) -> Result<(), Error> {
        let (ok, detail) = match &e.k {
            ExprK::Bin(op, a, b) if op.is_cmp() => {
                let va = self.expr(a)?;
                let vb = self.expr(b)?;
                let r = self.binop(*op, va.clone(), vb.clone(), e.pos)?;
                let ok = r.truthy().unwrap_or(false);
                (ok, format!("left = {}, right = {}", va.show(), vb.show()))
            }
            _ => {
                let v = self.expr(e)?;
                match v.truthy() {
                    Some(b) => (b, format!("value = {}", v.show())),
                    None => {
                        return Err(Error::pos(e.pos, format!("assert needs a true/false condition, got {}", v.type_name()))
                            .hint("compare values, e.g. `assert body.volume > 100`"));
                    }
                }
            }
        };
        let text = s.text.clone();
        self.asserts.push(AssertResult { line: s.pos.line, text: text.clone(), passed: ok });
        if !ok {
            let m = match msg {
                Some(me) => format!("\n    message: {}", self.expr(me)?.show()),
                None => String::new(),
            };
            self.failures.push(format!("line {}: {}\n    {}{}", s.pos.line, text, detail, m));
        }
        Ok(())
    }

    // ---------------------------------------------------------------- values

    fn lookup(&self, n: &str) -> Option<Value> {
        for l in self.locals.iter().rev() {
            if let Some(v) = l.get(n) {
                return Some(v.clone());
            }
        }
        if let Some(v) = self.globals.get(n) {
            return Some(v.clone());
        }
        match n {
            "pi" => Some(Value::Num(std::f64::consts::PI)),
            "tau" => Some(Value::Num(std::f64::consts::TAU)),
            _ => None,
        }
    }

    fn unknown_name(&self, n: &str, p: Pos) -> Error {
        let mut names: Vec<String> = self.globals.keys().cloned().collect();
        for l in &self.locals {
            names.extend(l.keys().cloned());
        }
        names.sort();
        let mut e = Error::pos(p, format!("`{}` is not defined", n));
        if let Some(s) = suggest(n, names.iter().map(|s| s.as_str()).chain(FUNCS.iter().map(|f| f.0))) {
            e = e.hint(format!("did you mean `{}`?", s));
        } else if FUNCS.iter().any(|f| f.0 == n) {
            e = e.hint(format!("`{}` is a function: call it with parentheses, e.g. `{}(...)`", n, n));
        } else {
            e = e.hint(format!("define it first with `let {} = ...`", n));
        }
        e
    }

    pub(crate) fn expr(&mut self, e: &Expr) -> Result<Value, Error> {
        match &e.k {
            ExprK::Num(v, u) => match u {
                None => Ok(Value::Num(*v)),
                Some(u) => {
                    if u == "deg" {
                        return Ok(Value::Num(*v));
                    }
                    if u == "rad" {
                        return Ok(Value::Num(m::deg(*v)));
                    }
                    match length_factor(u) {
                        Some(f) => Ok(Value::Num(*v * f / self.unit.mm())),
                        None => Err(Error::pos(e.pos, format!("unknown unit `{}` in `{}{}`", u, fmt_num(*v), u))
                            .hint("units are mm, cm, m, in, ft, um, deg and rad; write `2 * x` instead of `2x`")),
                    }
                }
            },
            ExprK::Str(s) => Ok(Value::Str(s.as_str().into())),
            ExprK::Bool(b) => Ok(Value::Bool(*b)),
            ExprK::Var(n) => self.lookup(n).ok_or_else(|| self.unknown_name(n, e.pos)),
            ExprK::List(items) => {
                let mut v = Vec::with_capacity(items.len());
                for it in items {
                    v.push(self.expr(it)?);
                }
                Ok(Value::List(Rc::new(v)))
            }
            ExprK::Comp(gens, cond, body) => {
                let mut out = Vec::new();
                self.comp(gens, 0, cond.as_deref(), body, &mut out)?;
                Ok(Value::List(Rc::new(out)))
            }
            ExprK::Neg(a) => {
                let v = self.expr(a)?;
                match v {
                    Value::Num(n) => Ok(Value::Num(-n)),
                    Value::List(_) => self.binop(BinOp::Mul, v, Value::Num(-1.0), e.pos),
                    other => Err(Error::pos(e.pos, format!("cannot negate a {}", other.type_name()))),
                }
            }
            ExprK::Not(a) => match self.expr(a)? {
                Value::Bool(b) => Ok(Value::Bool(!b)),
                v => Err(Error::pos(e.pos, format!("`not` needs true/false, got {}", v.type_name()))),
            },
            ExprK::If(c, a, b) => match self.expr(c)? {
                Value::Bool(true) => self.expr(a),
                Value::Bool(false) => self.expr(b),
                v => Err(Error::pos(c.pos, format!("`if` needs a true/false condition, got {}", v.type_name()))),
            },
            ExprK::Bin(op, a, b) => {
                if matches!(op, BinOp::And | BinOp::Or) {
                    let va = self.expr(a)?;
                    let ba = va.truthy().ok_or_else(|| Error::pos(a.pos, format!("`{}` needs true/false values, got {}", op.sym(), va.type_name())))?;
                    if (*op == BinOp::And && !ba) || (*op == BinOp::Or && ba) {
                        return Ok(Value::Bool(ba));
                    }
                    let vb = self.expr(b)?;
                    let bb = vb.truthy().ok_or_else(|| Error::pos(b.pos, format!("`{}` needs true/false values, got {}", op.sym(), vb.type_name())))?;
                    return Ok(Value::Bool(bb));
                }
                if matches!(op, BinOp::Add | BinOp::Sub) {
                    return self.chain(*op, e);
                }
                let va = self.expr(a)?;
                let vb = self.expr(b)?;
                self.binop(*op, va, vb, e.pos)
            }
            ExprK::Call(n, args) => self.call(n, args, e.pos),
            ExprK::Method(recv, n, args) => {
                let r = self.expr(recv)?;
                self.method(r, n, args, e.pos)
            }
            ExprK::Prop(recv, n) => {
                let r = self.expr(recv)?;
                self.prop(r, n, e.pos)
            }
            ExprK::Index(a, i) => {
                let va = self.expr(a)?;
                let vi = self.expr(i)?;
                match (&va, &vi) {
                    (Value::List(l), Value::Num(n)) => {
                        let len = l.len() as i64;
                        let k = if *n < 0.0 { len + *n as i64 } else { *n as i64 };
                        if n.fract() != 0.0 || k < 0 || k >= len {
                            return Err(Error::pos(i.pos, format!("index {} is out of range for a list of {} items", fmt_num(*n), len)));
                        }
                        Ok(l[k as usize].clone())
                    }
                    _ => Err(Error::pos(e.pos, format!("cannot index a {} with a {}", va.type_name(), vi.type_name()))),
                }
            }
        }
    }

    fn comp(&mut self, gens: &[(String, Expr)], k: usize, cond: Option<&Expr>, body: &Expr, out: &mut Vec<Value>) -> Result<(), Error> {
        if k == gens.len() {
            if let Some(c) = cond {
                match self.expr(c)? {
                    Value::Bool(true) => {}
                    Value::Bool(false) => return Ok(()),
                    v => return Err(Error::pos(c.pos, format!("the `if` filter needs true/false, got {}", v.type_name()))),
                }
            }
            out.push(self.expr(body)?);
            if out.len() > 1_000_000 {
                return Err(Error::pos(body.pos, "list comprehension produced more than 1,000,000 items"));
            }
            return Ok(());
        }
        let (name, src) = &gens[k];
        let items = match self.expr(src)? {
            Value::List(l) => l,
            v => {
                return Err(
                    Error::pos(src.pos, format!("`for {} in ...` needs a list or range, got {}", name, v.type_name())).hint("use a range such as `0..10`")
                )
            }
        };
        for it in items.iter() {
            let mut scope = map();
            scope.insert(name.clone(), it.clone());
            self.locals.push(scope);
            let r = self.comp(gens, k + 1, cond, body, out);
            self.locals.pop();
            r?;
        }
        Ok(())
    }

    /// `a + b + c` and `a - b - c` chains. For solids the right-hand operands
    /// are combined first (A - B - C = A - (B + C)), which is exact and fast.
    fn chain(&mut self, op: BinOp, e: &Expr) -> Result<Value, Error> {
        let mut operands: Vec<&Expr> = Vec::new();
        let mut cur = e;
        while let ExprK::Bin(o, a, b) = &cur.k {
            if *o != op {
                break;
            }
            operands.push(b);
            cur = a;
        }
        operands.push(cur);
        operands.reverse();
        let base = self.expr(operands[0])?;
        let is_geo = |v: &Value| matches!(v, Value::Solid(_)) || matches!(v, Value::List(l) if !l.is_empty() && l.iter().all(|x| matches!(x, Value::Solid(_))));
        if is_geo(&base) && operands.len() > 2 {
            let mut rest = Vec::new();
            for o in &operands[1..] {
                let v = self.expr(o)?;
                if !is_geo(&v) && !matches!(v, Value::Field(_)) {
                    return Err(Error::pos(o.pos, format!("cannot {} a {} and a solid", if op == BinOp::Add { "add" } else { "subtract" }, v.type_name())));
                }
                match v {
                    Value::List(l) => rest.extend(l.iter().cloned()),
                    v => rest.push(v),
                }
            }
            let rest_list = Value::List(Rc::new(rest));
            return self.binop(op, base, rest_list, e.pos);
        }
        let mut acc = base;
        for o in &operands[1..] {
            let v = self.expr(o)?;
            acc = self.binop(op, acc, v, o.pos)?;
        }
        Ok(acc)
    }

    // ----------------------------------------------------------- geometry

    fn seg_for(&self, explicit: Option<usize>) -> usize {
        explicit.or(self.seg).unwrap_or(48)
    }

    /// Error-bounded simplification of a mesh made from an organic shape at
    /// resolution `res` (unless turned off with `set simplify = false`).
    pub(crate) fn simplified(&self, mesh: Mesh, res: f64) -> Mesh {
        if self.simplify {
            crate::ops::simplify_within(&mesh, res * SIMPLIFY_TOL)
        } else {
            mesh
        }
    }

    fn res_for(&self, f: &Field) -> f64 {
        self.res.unwrap_or_else(|| {
            let d = f.bbox.diag();
            if d > 0.0 {
                d / 120.0
            } else {
                1.0
            }
        })
    }

    fn anon_shape(&self, mesh: Mesh, what: &str, p: Pos) -> Value {
        Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color: None, label: format!("<{} at line {}>", what, p.line).into() }))
    }

    /// Convert solids, organic shapes and lists of them into one solid.
    pub(crate) fn as_solid(&mut self, v: &Value, p: Pos, what: &str) -> Result<Rc<Shape>, Error> {
        match v {
            Value::Solid(s) => Ok(s.clone()),
            Value::Field(f) => {
                let res = self.res_for(f);
                let mesh = f.mesh(res).map_err(|e| Error::pos(p, format!("meshing `{}` failed: {}", what, e)))?;
                if mesh.tri.is_empty() {
                    if let Some(e) = empty_offset_error(f, p) {
                        return Err(e.part(what));
                    }
                }
                let mesh = self.simplified(mesh, res);
                check_valid(&mesh, p, what, "meshing")?;
                Ok(Rc::new(Shape { mesh: Rc::new(mesh), color: None, label: what.into() }))
            }
            Value::List(l) => {
                let mut meshes = Vec::new();
                let mut color = None;
                for it in l.iter() {
                    let s = self.as_solid(it, p, what)?;
                    color = color.or(s.color);
                    meshes.push((*s.mesh).clone());
                }
                if meshes.is_empty() {
                    return Ok(Rc::new(Shape { mesh: Rc::new(Mesh::new()), color, label: what.into() }));
                }
                let labels: Vec<String> = l.iter().filter_map(|x| if let Value::Solid(s) = x { Some(s.label.to_string()) } else { None }).collect();
                let mesh = union_all(meshes).map_err(|e| self.bool_error("union", &labels, e, p))?;
                Ok(Rc::new(Shape { mesh: Rc::new(mesh), color, label: what.into() }))
            }
            other => Err(Error::pos(p, format!("expected a solid for `{}`, got {}", what, other.type_name()))),
        }
    }

    fn bool_error(&self, what: &str, labels: &[String], e: crate::boolean::BoolError, p: Pos) -> Error {
        let names: Vec<String> = labels.iter().map(|l| format!("`{}`", l)).collect();
        let mut err = match e.operand {
            Some(i) if i < labels.len() && labels.len() == 2 => {
                Error::pos(p, format!("{} of {} failed: `{}` {}", what, names.join(" and "), labels[i], e.msg.trim_start_matches("operand ")))
            }
            _ => Error::pos(p, format!("{} of {} failed: {}", what, names.join(", "), e.msg)),
        };
        for l in labels {
            err = err.part(l);
        }
        err.hint("check that every input is a closed solid (`check` reports problems); imported meshes may need .repair()")
    }

    fn boolean_vals(&mut self, op: BoolOp, a: Value, b: Value, p: Pos) -> Result<Value, Error> {
        // Organic shapes combine as fields when both sides are fields.
        if let (Value::Field(fa), Value::Field(fb)) = (&a, &b) {
            let f = match op {
                BoolOp::Union => Field::union(vec![fa.clone(), fb.clone()]),
                BoolOp::Difference => Field::subtract(fa.clone(), fb.clone(), 0.0),
                BoolOp::Intersection => Field::intersect(fa.clone(), fb.clone(), 0.0),
            };
            return Ok(Value::Field(Rc::new(f)));
        }
        let sa = self.as_solid(&a, p, "left operand")?;
        let sb = self.as_solid(&b, p, "right operand")?;
        let what = match op {
            BoolOp::Union => "union",
            BoolOp::Difference => "difference",
            BoolOp::Intersection => "intersection",
        };
        let mesh = boolean(&sa.mesh, &sb.mesh, op).map_err(|e| self.bool_error(what, &[sa.label.to_string(), sb.label.to_string()], e, p))?;
        Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(mesh), color: sa.color, label: format!("<{} at line {}>", what, p.line).into() })))
    }

    fn binop(&mut self, op: BinOp, a: Value, b: Value, p: Pos) -> Result<Value, Error> {
        use Value::*;
        let geo = |v: &Value| matches!(v, Solid(_) | Field(_)) || matches!(v, List(l) if !l.is_empty() && l.iter().all(|x| matches!(x, Solid(_) | Field(_))));
        match (op, &a, &b) {
            (_, Num(x), Num(y)) => {
                let (x, y) = (*x, *y);
                let r = match op {
                    BinOp::Add => Num(x + y),
                    BinOp::Sub => Num(x - y),
                    BinOp::Mul => Num(x * y),
                    BinOp::Div => {
                        if y == 0.0 {
                            return Err(Error::pos(p, "division by zero"));
                        }
                        Num(x / y)
                    }
                    BinOp::Mod => {
                        if y == 0.0 {
                            return Err(Error::pos(p, "modulo by zero"));
                        }
                        Num(x - y * m::floor(x / y))
                    }
                    BinOp::Pow => Num(m::pow(x, y)),
                    BinOp::Lt => Bool(x < y),
                    BinOp::Le => Bool(x <= y),
                    BinOp::Gt => Bool(x > y),
                    BinOp::Ge => Bool(x >= y),
                    BinOp::Eq => Bool(x == y),
                    BinOp::Ne => Bool(x != y),
                    BinOp::Range => {
                        let n = m::ceil(y - x).max(0.0);
                        if n > 1e6 {
                            return Err(Error::pos(p, "range has more than 1,000,000 items"));
                        }
                        List(Rc::new((0..n as usize).map(|i| Num(x + i as f64)).collect()))
                    }
                    BinOp::Inter => return Err(Error::pos(p, "`&` (intersection) needs solids").hint("for numbers use `and` with comparisons")),
                    BinOp::And | BinOp::Or => unreachable!(),
                };
                if let Num(v) = r {
                    if !v.is_finite() {
                        return Err(Error::pos(p, format!("`{}` produced an invalid number", op.sym())));
                    }
                }
                Ok(r)
            }
            (BinOp::Eq, _, _) => Ok(Bool(values_eq(&a, &b))),
            (BinOp::Ne, _, _) => Ok(Bool(!values_eq(&a, &b))),
            (BinOp::Add, Str(x), _) => Ok(Str(format!("{}{}", x, b.show()).into())),
            (BinOp::Add, _, Str(y)) => Ok(Str(format!("{}{}", a.show(), y).into())),
            (BinOp::Add | BinOp::Sub | BinOp::Inter, _, _) if geo(&a) && geo(&b) => {
                let bop = match op {
                    BinOp::Add => BoolOp::Union,
                    BinOp::Sub => BoolOp::Difference,
                    _ => BoolOp::Intersection,
                };
                if bop == BoolOp::Union {
                    if let List(lb) = &b {
                        let mut all = vec![a.clone()];
                        all.extend(lb.iter().cloned());
                        if all.iter().all(|x| matches!(x, Solid(_))) {
                            let sh = self.as_solid(&List(Rc::new(all)), p, "union")?;
                            return Ok(Solid(sh));
                        }
                    }
                }
                self.boolean_vals(bop, a, b, p)
            }
            (BinOp::Sub, Profile(pa), Profile(pb)) => Ok(Profile(Rc::new(profile_sub(pa, pb, p)?))),
            (BinOp::Add | BinOp::Sub, List(x), List(y)) => {
                if x.len() != y.len() {
                    return Err(Error::pos(
                        p,
                        format!("cannot {} lists of different lengths ({} and {})", if op == BinOp::Add { "add" } else { "subtract" }, x.len(), y.len()),
                    ));
                }
                let mut out = Vec::with_capacity(x.len());
                for (u, v) in x.iter().zip(y.iter()) {
                    out.push(self.binop(op, u.clone(), v.clone(), p)?);
                }
                Ok(List(Rc::new(out)))
            }
            (BinOp::Mul | BinOp::Div, List(x), Num(_)) => {
                let mut out = Vec::with_capacity(x.len());
                for u in x.iter() {
                    out.push(self.binop(op, u.clone(), b.clone(), p)?);
                }
                Ok(List(Rc::new(out)))
            }
            (BinOp::Mul, Num(_), List(_)) => self.binop(op, b, a, p),
            (BinOp::Add, List(x), Solid(_)) | (BinOp::Add, List(x), Field(_)) if x.is_empty() => Ok(b),
            _ => {
                let mut e = Error::pos(p, format!("cannot apply `{}` to a {} and a {}", op.sym(), a.type_name(), b.type_name()));
                if matches!(op, BinOp::Mul) && (geo(&a) || geo(&b)) {
                    e = e.hint("use .scale(s) to scale a solid");
                } else if op.is_cmp() {
                    e = e.hint("comparisons work on numbers; use .volume, .size.x and similar to get numbers from solids");
                } else if geo(&a) || geo(&b) {
                    e = e.hint("`+`, `-` and `&` combine solids; use .move(...) to position them");
                }
                Err(e)
            }
        }
    }

    // -------------------------------------------------------------- calls

    fn bind(&mut self, fname: &str, names: &'static [&'static str], args: &[Arg], p: Pos) -> Result<Args, Error> {
        let mut vals: Vec<Option<(Value, Pos)>> = vec![None; names.len()];
        let mut k = 0;
        for a in args {
            let v = self.expr(&a.value)?;
            match &a.name {
                None => {
                    if k >= names.len() {
                        return Err(Error::pos(a.value.pos, format!("{}() takes at most {} arguments", fname, names.len())).hint(format!(
                            "call it as {}({})",
                            fname,
                            names.join(", ")
                        )));
                    }
                    vals[k] = Some((v, a.value.pos));
                    k += 1;
                }
                Some(n) => match names.iter().position(|x| x == n) {
                    Some(i) => {
                        if vals[i].is_some() {
                            return Err(Error::pos(a.value.pos, format!("{}(): argument `{}` given twice", fname, n)));
                        }
                        vals[i] = Some((v, a.value.pos));
                    }
                    None => {
                        let mut e = Error::pos(a.value.pos, format!("{}() has no argument named `{}`", fname, n));
                        e = match suggest(n, names.iter().copied()) {
                            Some(s) => e.hint(format!("did you mean `{}`?", s)),
                            None => e.hint(format!("arguments are: {}", names.join(", "))),
                        };
                        return Err(e);
                    }
                },
            }
        }
        Ok(Args { vals, names, fname: fname.to_string(), pos: p })
    }

    fn call(&mut self, n: &str, args: &[Arg], p: Pos) -> Result<Value, Error> {
        if let Some(Value::Func(f)) = self.lookup(n) {
            return self.call_user(&f, args, p);
        }
        let canon = match n {
            "cylinder" => "cyl",
            "cuboid" => "box",
            _ => n,
        };
        let names = match FUNCS.iter().find(|f| f.0 == canon) {
            Some(f) => f.1,
            None => {
                if let Some(v) = self.lookup(n) {
                    return Err(Error::pos(p, format!("`{}` is a {}, not a function", n, v.type_name())));
                }
                let mut e = Error::pos(p, format!("unknown function `{}`", n));
                if let Some(s) = suggest(n, FUNCS.iter().map(|f| f.0)) {
                    e = e.hint(format!("did you mean `{}`?", s));
                } else if METHODS.iter().any(|m| m.0 == n) {
                    e = e.hint(format!("`{}` is a method: write `shape.{}(...)`", n, n));
                } else {
                    e = e.hint("run `claykit spec` to list the available functions");
                }
                return Err(e);
            }
        };
        let a = self.bind(canon, names, args, p)?;
        super::builtins::call(self, canon, &a, p)
    }

    fn call_user(&mut self, f: &UserFn, args: &[Arg], p: Pos) -> Result<Value, Error> {
        if self.depth > 200 {
            return Err(Error::pos(p, format!("too much recursion in `{}`", f.name)));
        }
        let mut scope: FxHashMap<String, Value> = map();
        let mut k = 0;
        for a in args {
            let v = self.expr(&a.value)?;
            let name = match &a.name {
                Some(n) => {
                    if !f.params.iter().any(|q| &q.name == n) {
                        return Err(Error::pos(a.value.pos, format!("{}() has no parameter named `{}`", f.name, n)));
                    }
                    n.clone()
                }
                None => {
                    if k >= f.params.len() {
                        return Err(Error::pos(a.value.pos, format!("{}() takes {} arguments", f.name, f.params.len())));
                    }
                    k += 1;
                    f.params[k - 1].name.clone()
                }
            };
            scope.insert(name, v);
        }
        for q in f.params.iter() {
            if !scope.contains_key(&q.name) {
                match &q.default {
                    Some(d) => {
                        self.locals.push(scope.clone());
                        let v = self.expr(d);
                        self.locals.pop();
                        scope.insert(q.name.clone(), v?);
                    }
                    None => return Err(Error::pos(p, format!("{}(): missing argument `{}`", f.name, q.name))),
                }
            }
        }
        // Functions see globals and their own parameters only.
        let saved = std::mem::take(&mut self.locals);
        self.locals.push(scope);
        self.depth += 1;
        let r = self.expr(&f.body.clone());
        self.depth -= 1;
        self.locals = saved;
        r.map_err(|e| if e.notes.is_empty() { e.note(format!("in call to `{}` at line {}", f.name, p.line)) } else { e })
    }

    fn method(&mut self, r: Value, n: &str, args: &[Arg], p: Pos) -> Result<Value, Error> {
        let canon = match n {
            "translate" => "move",
            "colour" => "color",
            "bevel" => "chamfer",
            _ => n,
        };
        let names = match METHODS.iter().find(|m| m.0 == canon) {
            Some(m) => m.1,
            None => {
                let mut e = Error::pos(p, format!("{} has no method `{}`", r.type_name(), n));
                if let Some(s) = suggest(n, METHODS.iter().map(|m| m.0)) {
                    e = e.hint(format!("did you mean `.{}`?", s));
                } else if FUNCS.iter().any(|f| f.0 == n) {
                    e = e.hint(format!("`{}` is a function: write `{}(shape)`", n, n));
                }
                return Err(e);
            }
        };
        let a = self.bind(canon, names, args, p)?;
        // Lists of shapes: apply the method to every element.
        if let Value::List(l) = &r {
            if !matches!(canon, "linear" | "radial" | "grid" | "at")
                && !l.is_empty()
                && l.iter().all(|x| matches!(x, Value::Solid(_) | Value::Field(_) | Value::Profile(_)))
            {
                let mut out = Vec::with_capacity(l.len());
                for it in l.iter() {
                    out.push(super::builtins::method(self, it.clone(), canon, &a, p)?);
                }
                return Ok(Value::List(Rc::new(out)));
            }
        }
        super::builtins::method(self, r, canon, &a, p)
    }

    fn prop(&mut self, r: Value, n: &str, p: Pos) -> Result<Value, Error> {
        match &r {
            Value::List(l) => {
                let idx = match n {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => usize::MAX,
                };
                if idx != usize::MAX && l.len() >= 2 && l.len() <= 3 && idx < l.len() {
                    return Ok(l[idx].clone());
                }
                if l.iter().all(|x| matches!(x, Value::Solid(_))) && !l.is_empty() {
                    let s = self.as_solid(&r, p, "list")?;
                    return self.prop(Value::Solid(s), n, p);
                }
                Err(Error::pos(p, format!("a {} has no property `{}`", r.type_name(), n)).hint("vectors have .x, .y and .z"))
            }
            Value::Obj(o) => o.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).ok_or_else(|| {
                let keys: Vec<&str> = o.iter().map(|(k, _)| k.as_str()).collect();
                Error::pos(p, format!("record has no field `{}`", n)).hint(format!("fields are: {}", keys.join(", ")))
            }),
            Value::Solid(_) | Value::Field(_) => {
                let s = self.as_solid(&r, p, "shape")?;
                super::builtins::solid_prop(&s, n, p)
            }
            Value::Profile(pr) => match n {
                "area" => Ok(Value::Num(profile_area(pr))),
                _ => Err(Error::pos(p, format!("a profile has no property `{}`", n)).hint("profiles have .area")),
            },
            _ => Err(Error::pos(p, format!("a {} has no property `{}`", r.type_name(), n))),
        }
    }
}

/// The error for an organic shape that meshed to nothing because an inward
/// offset (`.offset(-d)`) is deeper than the shape: names the offset and the
/// deepest one that leaves something. None for other empty shapes.
pub(crate) fn empty_offset_error(f: &Field, p: Pos) -> Option<Error> {
    let mut node = &f.node;
    while let crate::sdf::Node::Xf(_, _, inner) = node {
        node = &inner.node;
    }
    let crate::sdf::Node::Offset(d, inner) = node else { return None };
    if *d >= 0.0 || inner.bbox.is_empty() {
        return None;
    }
    // Deepest point of the shape below its surface, sampled on a grid.
    let (lo, size) = (inner.bbox.min, inner.bbox.size());
    let n = 33;
    let mut deep: f64 = 0.0;
    for k in 0..n {
        for j in 0..n {
            for i in 0..n {
                let t = |c: usize, ax: usize| lo[ax] + size[ax] * c as f64 / (n - 1) as f64;
                deep = deep.max(-inner.eval([t(i, 0), t(j, 1), t(k, 2)]));
            }
        }
    }
    Some(
        Error::pos(p, format!("offset({}) removes the whole shape: no point of it is more than about {} below its surface", fmt_num(*d), fmt_num(deep)))
            .hint(format!("use an offset above -{}", fmt_num(deep))),
    )
}

pub(crate) fn check_valid(m: &Mesh, p: Pos, what: &str, op: &str) -> Result<(), Error> {
    let r = m.report();
    if !r.is_solid() {
        return Err(Error::pos(p, format!("{} of `{}` produced an invalid solid: {}", op, what, r.problems())).part(what));
    }
    Ok(())
}

fn values_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::List(x), Value::List(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| values_eq(u, v)),
        _ => false,
    }
}

pub(crate) fn profile_area(p: &Profile) -> f64 {
    poly2d::signed_area(&p.outer).abs() - p.holes.iter().map(|h| poly2d::signed_area(h).abs()).sum::<f64>()
}

fn point_in_poly(p: P2, poly: &[P2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

fn segs_cross(a: &[P2], b: &[P2]) -> bool {
    let o = |p: P2, q: P2, r: P2| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    for i in 0..a.len() {
        let (p, q) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (r, s) = (b[j], b[(j + 1) % b.len()]);
            let (d1, d2, d3, d4) = (o(p, q, r), o(p, q, s), o(r, s, p), o(r, s, q));
            if d1 * d2 <= 0.0 && d3 * d4 <= 0.0 && (d1 != 0.0 || d2 != 0.0) {
                return true;
            }
        }
    }
    false
}

/// Profile difference, limited to cutting holes that lie fully inside.
fn profile_sub(a: &Profile, b: &Profile, p: Pos) -> Result<Profile, Error> {
    if !b.holes.is_empty() {
        return Err(Error::pos(p, "cannot subtract a profile that has holes"));
    }
    let inside = b.outer.iter().all(|&q| point_in_poly(q, &a.outer)) && !segs_cross(&a.outer, &b.outer);
    let clear =
        a.holes.iter().all(|h| !segs_cross(h, &b.outer) && !b.outer.iter().any(|&q| point_in_poly(q, h)) && !h.iter().any(|&q| point_in_poly(q, &b.outer)));
    if !inside || !clear {
        return Err(Error::pos(p, "2D subtraction only supports holes that lie fully inside the outline without touching other holes")
            .hint("extrude both profiles and subtract the solids instead"));
    }
    let mut hole = b.outer.clone();
    if poly2d::signed_area(&hole) > 0.0 {
        hole.reverse();
    }
    let mut out = a.clone();
    out.holes.push(hole);
    Ok(out)
}

/// Transform helper shared by solids and organic shapes.
pub(crate) fn xform_value(v: &Value, x: &Xform, p: Pos) -> Result<Value, Error> {
    match v {
        Value::Solid(s) => Ok(Value::Solid(Rc::new(Shape { mesh: Rc::new(s.mesh.transform(x)), color: s.color, label: s.label.clone() }))),
        Value::Field(f) => Ok(Value::Field(Rc::new(f.transformed(x)))),
        _ => Err(Error::pos(p, format!("cannot transform a {}", v.type_name()))),
    }
}

impl Ev<'_> {
    pub(crate) fn seg(&self, a: &Args) -> Result<usize, Error> {
        let s = if a.has("seg") { Some(a.int("seg", 3, 1024)?) } else { None };
        Ok(self.seg_for(s))
    }
    pub(crate) fn unit_mm(&self) -> f64 {
        self.unit.mm()
    }
    pub(crate) fn host(&self) -> &dyn Host {
        self.host
    }
    pub(crate) fn res(&self) -> Option<f64> {
        self.res
    }
    pub(crate) fn field_res(&self, f: &Field) -> f64 {
        self.res_for(f)
    }
    pub(crate) fn shape(&self, mesh: Mesh, what: &str, p: Pos) -> Value {
        self.anon_shape(mesh, what, p)
    }
    pub(crate) fn bool_err(&self, what: &str, labels: &[String], e: crate::boolean::BoolError, p: Pos) -> Error {
        self.bool_error(what, labels, e, p)
    }
    pub(crate) fn boolean_values(&mut self, op: BoolOp, a: Value, b: Value, p: Pos) -> Result<Value, Error> {
        self.boolean_vals(op, a, b, p)
    }
    pub(crate) fn warn(&mut self, w: String) {
        self.warnings.push(w);
    }
}

/// Accessors used by the builtins module.
impl Args {
    pub(crate) fn a_num(&self, n: &str) -> Result<f64, Error> {
        self.num(n)
    }
    pub(crate) fn a_num_or(&self, n: &str, d: f64) -> Result<f64, Error> {
        self.num_or(n, d)
    }
    pub(crate) fn a_pos(&self, n: &str) -> Result<f64, Error> {
        self.pos_num(n)
    }
    pub(crate) fn a_int(&self, n: &str, lo: i64, hi: i64) -> Result<usize, Error> {
        self.int(n, lo, hi)
    }
    pub(crate) fn a_bool(&self, n: &str, d: bool) -> Result<bool, Error> {
        self.bool_or(n, d)
    }
    pub(crate) fn a_str(&self, n: &str, d: &str) -> Result<String, Error> {
        self.str_or(n, d)
    }
    pub(crate) fn a_vec3(&self, n: &str) -> Result<V3, Error> {
        self.vec3(n)
    }
    pub(crate) fn a_val(&self, n: &str) -> Result<&Value, Error> {
        self.val(n)
    }
    pub(crate) fn a_has(&self, n: &str) -> bool {
        self.has(n)
    }
    pub(crate) fn a_at(&self, n: &str) -> Pos {
        self.at(n)
    }
    pub(crate) fn a_name(&self) -> &str {
        &self.fname
    }
}

pub(crate) fn ops_err(p: Pos, what: &str, e: String) -> Error {
    Error::pos(p, format!("{}: {}", what, e))
}

pub(crate) fn need_profile(v: &Value, p: Pos, fname: &str) -> Result<Rc<Profile>, Error> {
    match v {
        Value::Profile(pr) => Ok(pr.clone()),
        Value::List(l) => {
            let pts: Option<Vec<P2>> = l.iter().map(|x| x.as_p2()).collect();
            match pts {
                Some(pts) if pts.len() >= 3 => Ok(Rc::new(make_profile(pts, p)?)),
                _ => Err(Error::pos(p, format!("{}(): expected a profile or a list of [x, y] points", fname))),
            }
        }
        _ => Err(Error::pos(p, format!("{}(): expected a profile (rect, circle, polygon...), got {}", fname, v.type_name()))),
    }
}

pub(crate) fn make_profile(pts: Vec<P2>, p: Pos) -> Result<Profile, Error> {
    let mut pts = poly2d::clean(&pts);
    if pts.len() < 3 {
        return Err(Error::pos(p, "a polygon needs at least 3 distinct points"));
    }
    if !poly2d::is_simple(&pts) {
        return Err(Error::pos(p, "polygon edges cross each other").hint("list the points in order around the outline"));
    }
    if poly2d::signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    Ok(Profile { outer: pts, holes: Vec::new() })
}

/// The variable at the start of a method chain (`a` in `a.move(1).color("red")`).
/// Simplification tolerance as a fraction of the meshing resolution.
pub(crate) const SIMPLIFY_TOL: f64 = 0.1;

pub(crate) fn chain_root(e: &Expr) -> Option<(&str, &str)> {
    let mut cur = e;
    let mut first_method = None;
    while let ExprK::Method(recv, m, _) = &cur.k {
        first_method = Some(m.as_str());
        cur = recv;
    }
    match (&cur.k, first_method) {
        (ExprK::Var(n), Some(m)) => Some((n.as_str(), m)),
        _ => None,
    }
}

/// `name.method(...)` on its own line: explain the two correct forms.
pub(crate) fn bare_shape_error(e: &Expr, text: &str) -> Option<Error> {
    let (n, m) = chain_root(e)?;
    let line = text.trim();
    Some(
        Error::pos(e.pos, format!("`{}.{}(...)` on its own line does not change `{}`: methods return a new shape", n, m, n))
            .hint(format!("assign the result: `{} = {}`, or chain it where `{}` is defined: `part {} = ... .{}(...)`", n, line, n, n, m)),
    )
}

fn unused_shape(p: Pos) -> Error {
    Error::pos(p, "this shape is not used: a shape on its own line is not an output")
        .hint("give it a name: `part name = ...` makes an output part, `let name = ...` a value to use later")
}
