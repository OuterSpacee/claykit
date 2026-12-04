//! The same model as a JSON operation graph.
//!
//! ```json
//! {"units": "mm", "set": {"seg": 64},
//!  "nodes": [
//!    {"part": "plate", "op": "box", "args": [80, 60, 6]},
//!    {"let": "hole", "op": "cyl", "kw": {"r": 3, "h": 20}, "then": [{"op": "move", "kw": {"x": 20}}]},
//!    {"part": "body", "op": "difference", "args": ["$plate", ["$hole"]]},
//!    {"assert": "body.volume > 1000", "msg": "too light"}]}
//! ```
//! Strings starting with `$` refer to names, strings starting with `=` are
//! script expressions, `{"op": ...}` objects are nested calls.

use super::parse::{parse_expr, relocate, Arg, Expr, ExprK, Pos, Stmt, StmtK};
use super::Error;
use crate::json::Json;

fn nerr(node: usize, msg: impl Into<String>) -> Error {
    let mut e = Error::at(node as u32, 1, msg);
    e.json = true;
    e
}

fn expr_str(s: &str, node: usize) -> Result<Expr, Error> {
    let mut e = parse_expr(s).map_err(|mut e| {
        e.msg = format!("in expression \"{}\": {}", s, e.msg);
        e.line = node as u32;
        e.json = true;
        e
    })?;
    relocate(&mut e, node as u32);
    Ok(e)
}

fn value(j: &Json, node: usize) -> Result<Expr, Error> {
    let pos = Pos { line: node as u32, col: 1, len: 1 };
    Ok(match j {
        Json::Num(n) => Expr { k: ExprK::Num(*n, None), pos },
        Json::Bool(b) => Expr { k: ExprK::Bool(*b), pos },
        Json::Str(s) => {
            if let Some(name) = s.strip_prefix('$') {
                Expr { k: ExprK::Var(name.to_string()), pos }
            } else if let Some(x) = s.strip_prefix('=') {
                expr_str(x, node)?
            } else {
                Expr { k: ExprK::Str(s.clone()), pos }
            }
        }
        Json::Arr(a) => Expr { k: ExprK::List(a.iter().map(|x| value(x, node)).collect::<Result<_, _>>()?), pos },
        Json::Obj(_) => {
            if let Some(x) = j.get("expr").and_then(|x| x.as_str()) {
                expr_str(x, node)?
            } else if j.get("op").is_some() {
                call(j, node)?
            } else {
                return Err(nerr(node, "objects inside arguments must have \"op\" or \"expr\""));
            }
        }
        Json::Null => return Err(nerr(node, "null is not a valid value")),
    })
}

fn args_of(j: &Json, node: usize) -> Result<Vec<Arg>, Error> {
    let mut out = Vec::new();
    if let Some(a) = j.get("args") {
        match a {
            Json::Arr(items) => {
                for it in items {
                    out.push(Arg { name: None, value: value(it, node)? });
                }
            }
            other => out.push(Arg { name: None, value: value(other, node)? }),
        }
    }
    if let Some(kw) = j.get("kw") {
        match kw {
            Json::Obj(o) => {
                for (k, v) in o {
                    out.push(Arg { name: Some(k.clone()), value: value(v, node)? });
                }
            }
            _ => return Err(nerr(node, "\"kw\" must be an object of named arguments")),
        }
    }
    Ok(out)
}

fn call(j: &Json, node: usize) -> Result<Expr, Error> {
    let pos = Pos { line: node as u32, col: 1, len: 1 };
    let op = j.get("op").and_then(|x| x.as_str()).ok_or_else(|| nerr(node, "\"op\" must be a string"))?;
    let mut e = Expr { k: ExprK::Call(op.to_string(), args_of(j, node)?), pos };
    if let Some(then) = j.get("then") {
        let steps = then.as_arr().ok_or_else(|| nerr(node, "\"then\" must be a list of {\"op\": ...} method calls"))?;
        for st in steps {
            let m = st.get("op").and_then(|x| x.as_str()).ok_or_else(|| nerr(node, "every \"then\" step needs \"op\""))?;
            e = Expr { k: ExprK::Method(Box::new(e), m.to_string(), args_of(st, node)?), pos };
        }
    }
    Ok(e)
}

fn rhs(j: &Json, node: usize) -> Result<Expr, Error> {
    if let Some(v) = j.get("value") {
        return value(v, node);
    }
    if let Some(x) = j.get("expr").and_then(|x| x.as_str()) {
        return expr_str(x, node);
    }
    if j.get("op").is_some() {
        return call(j, node);
    }
    Err(nerr(node, "node needs \"op\", \"value\" or \"expr\""))
}

/// Convert a JSON graph into program statements.
pub fn to_program(src: &str) -> Result<Vec<Stmt>, Error> {
    let j = Json::parse(src).map_err(|e| nerr(0, e))?;
    if !matches!(j, Json::Obj(_)) {
        return Err(nerr(0, "the model must be a JSON object with \"nodes\""));
    }
    let mut out = Vec::new();
    let p0 = Pos { line: 0, col: 1, len: 1 };
    if let Some(u) = j.get("units") {
        let u = u.as_str().ok_or_else(|| nerr(0, "\"units\" must be a string"))?;
        out.push(Stmt { k: StmtK::Units(u.to_string()), pos: p0, text: format!("units {}", u) });
    }
    if let Some(Json::Obj(o)) = j.get("set") {
        for (k, v) in o {
            out.push(Stmt { k: StmtK::Set(k.clone(), value(v, 0)?), pos: p0, text: format!("set {}", k) });
        }
    }
    let nodes = j.get("nodes").and_then(|n| n.as_arr()).ok_or_else(|| nerr(0, "missing \"nodes\" list"))?;
    for (i, n) in nodes.iter().enumerate() {
        let node = i + 1;
        let pos = Pos { line: node as u32, col: 1, len: 1 };
        let text = n.to_string();
        let k = if let Some(name) = n.get("let").or_else(|| n.get("part")) {
            let name = name.as_str().ok_or_else(|| nerr(node, "the name must be a string"))?.to_string();
            let e = rhs(n, node)?;
            if n.get("part").is_some() {
                StmtK::Part(name, e)
            } else {
                StmtK::Let(name, e)
            }
        } else if let Some(name) = n.get("set") {
            let name = name.as_str().ok_or_else(|| nerr(node, "\"set\" must name an existing value"))?.to_string();
            StmtK::Assign(name, rhs(n, node)?)
        } else if let Some(a) = n.get("assert") {
            let a = a.as_str().ok_or_else(|| nerr(node, "\"assert\" must be an expression string"))?;
            let msg = match n.get("msg") {
                Some(m) => Some(value(&Json::Str(m.as_str().unwrap_or("").to_string()), node)?),
                None => None,
            };
            StmtK::Assert(expr_str(a, node)?, msg)
        } else if let Some(p) = n.get("print") {
            let p = p.as_str().ok_or_else(|| nerr(node, "\"print\" must be an expression string"))?;
            StmtK::Print(vec![expr_str(p, node)?])
        } else if let Some(s) = n.get("stmt").and_then(|s| s.as_str()) {
            let toks = super::lex::lex(s).map_err(|mut e| {
                e.line = node as u32;
                e.json = true;
                e
            })?;
            let mut prog = super::parse::parse(&toks, s).map_err(|mut e| {
                e.line = node as u32;
                e.json = true;
                e
            })?;
            if prog.len() != 1 {
                return Err(nerr(node, "\"stmt\" must contain exactly one statement"));
            }
            let mut st = prog.remove(0);
            st.pos = pos;
            match &mut st.k {
                StmtK::Let(_, e) | StmtK::Part(_, e) | StmtK::Assign(_, e) | StmtK::Set(_, e) | StmtK::Expr(e) => relocate(e, node as u32),
                StmtK::Assert(e, m) => {
                    relocate(e, node as u32);
                    if let Some(m) = m {
                        relocate(m, node as u32);
                    }
                }
                StmtK::Print(v) => v.iter_mut().for_each(|e| relocate(e, node as u32)),
                _ => {}
            }
            out.push(st);
            continue;
        } else if n.get("op").is_some() || n.get("expr").is_some() {
            StmtK::Expr(rhs(n, node)?)
        } else {
            return Err(nerr(node, "unknown node: use \"let\", \"part\", \"set\", \"assert\", \"print\", \"stmt\" or \"op\""));
        };
        out.push(Stmt { k, pos, text });
    }
    Ok(out)
}

/// Convert a script into an equivalent JSON graph (one node per statement).
pub fn from_script(src: &str) -> Result<Json, Error> {
    let toks = super::lex::lex(src)?;
    let prog = super::parse::parse(&toks, src)?;
    let mut nodes = Vec::new();
    let mut root = Json::obj();
    for s in &prog {
        let after_eq = |t: &str| t.split_once('=').map(|x| x.1.trim().to_string()).unwrap_or_default();
        let n = match &s.k {
            StmtK::Units(u) => {
                root.push("units", u.as_str());
                continue;
            }
            StmtK::Let(name, _) => Json::obj().with("let", name.as_str()).with("expr", after_eq(&s.text)),
            StmtK::Part(name, _) => Json::obj().with("part", name.as_str()).with("expr", after_eq(&s.text)),
            StmtK::Assign(name, _) => Json::obj().with("set", name.as_str()).with("expr", after_eq(&s.text)),
            _ => Json::obj().with("stmt", s.text.as_str()),
        };
        nodes.push(n);
    }
    root.push("nodes", Json::Arr(nodes));
    Ok(root)
}
