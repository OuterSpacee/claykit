//! Static checks that do not run the model. Silent when the script is clean.

use super::eval::{FUNCS, METHODS};
use super::parse::{Expr, ExprK, Stmt, StmtK};
use super::Error;
use crate::util::{map, set, FxHashMap, FxHashSet};

/// One lint finding.
#[derive(Clone, Debug, PartialEq)]
pub struct Lint {
    pub line: u32,
    pub col: u32,
    pub msg: String,
    pub hint: Option<String>,
}

impl Lint {
    pub fn render(&self) -> String {
        match &self.hint {
            Some(h) => format!("line {}, col {}: {} (hint: {})", self.line, self.col, self.msg, h),
            None => format!("line {}, col {}: {}", self.line, self.col, self.msg),
        }
    }
}

const CONSTS: [&str; 2] = ["pi", "tau"];
const ALIASES_F: [(&str, &str); 2] = [("cylinder", "cyl"), ("cuboid", "box")];
const ALIASES_M: [(&str, &str); 3] = [("translate", "move"), ("colour", "color"), ("bevel", "chamfer")];

struct L {
    out: Vec<Lint>,
    globals: FxHashSet<String>,
    fns: FxHashMap<String, Vec<String>>,
    used: FxHashSet<String>,
}

fn close(a: &str, cands: impl Iterator<Item = String>) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for c in cands {
        let d = edit(a, &c);
        if d <= 2.max(a.len() / 4) && d < a.len() && best.as_ref().map(|b| d < b.0).unwrap_or(true) {
            best = Some((d, c));
        }
    }
    best.map(|b| b.1)
}

fn edit(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let c = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c);
        }
        prev = cur;
    }
    prev[b.len()]
}

impl L {
    fn push(&mut self, e: &Expr, msg: String, hint: Option<String>) {
        self.out.push(Lint { line: e.pos.line, col: e.pos.col, msg, hint });
    }

    fn known(&self, n: &str, locals: &[FxHashSet<String>]) -> bool {
        CONSTS.contains(&n) || self.globals.contains(n) || locals.iter().any(|s| s.contains(n))
    }

    fn expr(&mut self, e: &Expr, locals: &mut Vec<FxHashSet<String>>) {
        match &e.k {
            ExprK::Var(n) => {
                self.used.insert(n.clone());
                if !self.known(n, locals) {
                    let mut cands: Vec<String> = self.globals.iter().cloned().collect();
                    for s in locals.iter() {
                        cands.extend(s.iter().cloned());
                    }
                    cands.sort();
                    let hint = close(n, cands.into_iter()).map(|s| format!("did you mean `{}`?", s));
                    self.push(e, format!("`{}` is not defined here", n), hint);
                }
            }
            ExprK::List(v) => v.iter().for_each(|x| self.expr(x, locals)),
            ExprK::Comp(gens, cond, body) => {
                let mut scope = set();
                for (n, x) in gens {
                    locals.push(scope.clone());
                    self.expr(x, locals);
                    locals.pop();
                    scope.insert(n.clone());
                }
                locals.push(scope);
                if let Some(c) = cond {
                    self.expr(c, locals);
                }
                self.expr(body, locals);
                locals.pop();
            }
            ExprK::Neg(a) | ExprK::Not(a) | ExprK::Prop(a, _) => self.expr(a, locals),
            ExprK::Bin(_, a, b) | ExprK::Index(a, b) => {
                self.expr(a, locals);
                self.expr(b, locals);
            }
            ExprK::If(a, b, c) => {
                self.expr(a, locals);
                self.expr(b, locals);
                self.expr(c, locals);
            }
            ExprK::Call(n, args) => {
                self.used.insert(n.clone());
                let canon = ALIASES_F.iter().find(|a| a.0 == n).map(|a| a.1).unwrap_or(n);
                if let Some(params) = self.fns.get(n).cloned() {
                    for a in args {
                        if let Some(name) = &a.name {
                            if !params.contains(name) {
                                self.push(&a.value, format!("{}() has no parameter named `{}`", n, name), Some(format!("parameters: {}", params.join(", "))));
                            }
                        }
                    }
                } else if let Some(f) = FUNCS.iter().find(|f| f.0 == canon) {
                    for a in args {
                        if let Some(name) = &a.name {
                            if !f.1.contains(&name.as_str()) {
                                self.push(&a.value, format!("{}() has no parameter named `{}`", n, name), Some(format!("parameters: {}", f.1.join(", "))));
                            }
                        }
                    }
                } else {
                    let hint = close(n, FUNCS.iter().map(|f| f.0.to_string()).chain(self.fns.keys().cloned()))
                        .map(|s| format!("did you mean `{}`?", s))
                        .or_else(|| METHODS.iter().any(|m| m.0 == n).then(|| format!("`{}` is a method: write `shape.{}(...)`", n, n)));
                    self.push(e, format!("unknown function `{}`", n), hint);
                }
                for a in args {
                    self.expr(&a.value, locals);
                }
            }
            ExprK::Method(r, n, args) => {
                self.expr(r, locals);
                let canon = ALIASES_M.iter().find(|a| a.0 == n).map(|a| a.1).unwrap_or(n);
                match METHODS.iter().find(|m| m.0 == canon) {
                    Some(m) => {
                        for a in args {
                            if let Some(name) = &a.name {
                                if !m.1.contains(&name.as_str()) {
                                    self.push(&a.value, format!(".{}() has no parameter named `{}`", n, name), Some(format!("parameters: {}", m.1.join(", "))));
                                }
                            }
                        }
                    }
                    None => {
                        let hint = close(n, METHODS.iter().map(|m| m.0.to_string())).map(|s| format!("did you mean `.{}`?", s));
                        self.push(e, format!("unknown method `.{}`", n), hint);
                    }
                }
                for a in args {
                    self.expr(&a.value, locals);
                }
            }
            ExprK::Num(..) | ExprK::Str(_) | ExprK::Bool(_) => {}
        }
    }
}

/// Lint a script. Parse errors are reported as a single finding.
pub fn lint(src: &str) -> Vec<Lint> {
    let prog = match super::lex::lex(src).and_then(|t| super::parse::parse(&t, src)) {
        Ok(p) => p,
        Err(e) => return vec![from_err(&e)],
    };
    lint_program(&prog)
}

fn from_err(e: &Error) -> Lint {
    Lint { line: e.line, col: e.col, msg: e.msg.clone(), hint: e.hint.clone() }
}

/// Built-in functions that return shapes or profiles.
const SHAPE_FUNCS: &[&str] = &[
    "box",
    "cube",
    "cyl",
    "cone",
    "sphere",
    "torus",
    "text",
    "extrude",
    "revolve",
    "sweep",
    "loft",
    "rect",
    "circle",
    "ngon",
    "polygon",
    "ball",
    "ellipsoid",
    "capsule",
    "tube",
    "blend",
    "union",
    "difference",
    "intersection",
    "import",
];

/// Does this expression obviously evaluate to a shape?
fn makes_shape(e: &Expr) -> bool {
    match &e.k {
        ExprK::Call(n, _) => SHAPE_FUNCS.contains(&n.as_str()),
        ExprK::Method(r, _, _) => makes_shape(r),
        ExprK::Bin(_, a, b) => makes_shape(a) || makes_shape(b),
        _ => false,
    }
}

pub fn lint_program(prog: &[Stmt]) -> Vec<Lint> {
    let mut l = L { out: Vec::new(), globals: set(), fns: map(), used: set() };
    let mut lets: Vec<(String, u32, u32)> = Vec::new();
    let mut parts: FxHashMap<String, u32> = map();
    let mut n_parts = 0;
    let mut has_solid_expr = false;
    for (i, s) in prog.iter().enumerate() {
        let mut locals: Vec<FxHashSet<String>> = Vec::new();
        let builtin = |n: &str| FUNCS.iter().any(|f| f.0 == n) || CONSTS.contains(&n);
        match &s.k {
            StmtK::Units(_) if i > 0 => l.out.push(Lint {
                line: s.pos.line,
                col: s.pos.col,
                msg: "`units` must be the first statement".into(),
                hint: Some("move it to the top of the file".into()),
            }),
            StmtK::Units(_) => {}
            StmtK::Let(n, e) | StmtK::Part(n, e) => {
                l.expr(e, &mut locals);
                if builtin(n) {
                    l.out.push(Lint {
                        line: s.pos.line,
                        col: s.pos.col,
                        msg: format!("`{}` hides the built-in of the same name", n),
                        hint: Some("pick another name".into()),
                    });
                }
                if matches!(s.k, StmtK::Part(..)) {
                    n_parts += 1;
                    if let Some(prev) = parts.insert(n.clone(), s.pos.line) {
                        l.out.push(Lint { line: s.pos.line, col: s.pos.col, msg: format!("part `{}` is already defined on line {}", n, prev), hint: None });
                    }
                } else if !l.globals.contains(n) {
                    lets.push((n.clone(), s.pos.line, s.pos.col));
                }
                l.globals.insert(n.clone());
            }
            StmtK::Assign(n, e) => {
                l.expr(e, &mut locals);
                if !l.globals.contains(n) {
                    l.out.push(Lint {
                        line: s.pos.line,
                        col: s.pos.col,
                        msg: format!("`{}` is assigned before it is defined", n),
                        hint: Some(format!("write `let {} = ...` first", n)),
                    });
                }
                l.globals.insert(n.clone());
            }
            StmtK::Fn(n, params, body) => {
                if builtin(n) {
                    l.out.push(Lint {
                        line: s.pos.line,
                        col: s.pos.col,
                        msg: format!("`{}` hides the built-in of the same name", n),
                        hint: Some("pick another name".into()),
                    });
                }
                l.fns.insert(n.clone(), params.iter().map(|p| p.name.clone()).collect());
                l.globals.insert(n.clone());
                let mut scope = set();
                for p in params.iter() {
                    if let Some(d) = &p.default {
                        l.expr(d, &mut locals);
                    }
                    scope.insert(p.name.clone());
                }
                locals.push(scope);
                l.expr(body, &mut locals);
            }
            StmtK::Assert(e, m) => {
                l.expr(e, &mut locals);
                if let Some(m) = m {
                    l.expr(m, &mut locals);
                }
            }
            StmtK::Print(v) => v.iter().for_each(|e| l.expr(e, &mut locals)),
            StmtK::Set(n, e) => {
                if n != "seg" && n != "res" {
                    l.out.push(Lint {
                        line: s.pos.line,
                        col: s.pos.col,
                        msg: format!("unknown setting `{}`", n),
                        hint: Some("settings are `seg` and `res`".into()),
                    });
                }
                l.expr(e, &mut locals);
            }
            StmtK::Expr(e) => {
                l.expr(e, &mut locals);
                if let Some(err) = super::eval::bare_shape_error(e, &s.text) {
                    l.out.push(Lint { line: e.pos.line, col: e.pos.col, msg: err.msg, hint: err.hint });
                } else if makes_shape(e) {
                    l.out.push(Lint {
                        line: e.pos.line,
                        col: e.pos.col,
                        msg: "this shape is not used: a shape on its own line is not an output".into(),
                        hint: Some("give it a name: `part name = ...` makes an output part, `let name = ...` a value to use later".into()),
                    });
                }
                has_solid_expr = true;
            }
        }
    }
    for (n, line, col) in lets {
        if !l.used.contains(&n) && !n.starts_with('_') {
            l.out.push(Lint {
                line,
                col,
                msg: format!("`{}` is never used", n),
                hint: Some(format!("make it a part (`part {} = ...`) to output it, or remove it", n)),
            });
        }
    }
    if n_parts == 0 && !has_solid_expr && !prog.is_empty() && prog.iter().all(|s| !matches!(s.k, StmtK::Assert(..) | StmtK::Print(..))) {
        l.out.push(Lint { line: 1, col: 1, msg: "the script defines no parts".into(), hint: Some("write `part name = ...` for every solid to output".into()) });
    }
    l.out.sort_by_key(|x| (x.line, x.col));
    l.out.dedup();
    l.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_script_is_silent() {
        let src = "units mm\nlet w = 40\nfn peg(r=2) = cyl(r, 10)\npart plate = box(w, 30, 4) - peg().move(x=5)\nassert plate.volume > 0\n";
        assert!(lint(src).is_empty(), "{:?}", lint(src));
    }

    #[test]
    fn finds_problems() {
        let src = "let unused = 3\npart a = bx(10)\npart b = box(10, 10, 10).mvoe(x=1)\npart c = cyl(r=1, height=3)\nprint q\n";
        let l: Vec<String> = lint(src).iter().map(|x| x.render()).collect();
        let all = l.join("\n");
        assert!(all.contains("`unused` is never used"), "{}", all);
        assert!(all.contains("unknown function `bx`") && all.contains("`box`"), "{}", all);
        assert!(all.contains("unknown method `.mvoe`") && all.contains("`.move`"), "{}", all);
        assert!(all.contains("no parameter named `height`"), "{}", all);
        assert!(all.contains("`q` is not defined"), "{}", all);
    }
}
