//! Parser: tokens to AST.

use super::lex::{Tok, Token};
use super::Error;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    And,
    Or,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    Inter,
    Range,
}

impl BinOp {
    pub fn sym(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Pow => "^",
            BinOp::And => "and",
            BinOp::Or => "or",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Inter => "&",
            BinOp::Range => "..",
        }
    }
    pub fn is_cmp(self) -> bool {
        matches!(self, BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne)
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: Option<String>,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub enum ExprK {
    Num(f64, Option<String>),
    Str(String),
    Bool(bool),
    Var(String),
    List(Vec<Expr>),
    /// `[for x in xs, y in ys: body]` (optionally `if cond`).
    Comp(Vec<(String, Expr)>, Option<Box<Expr>>, Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Arg>),
    Method(Box<Expr>, String, Vec<Arg>),
    Prop(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub k: ExprK,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub default: Option<Expr>,
}

#[derive(Clone, Debug)]
pub enum StmtK {
    Let(String, Expr),
    Part(String, Expr),
    Assign(String, Expr),
    Fn(String, Rc<Vec<Param>>, Rc<Expr>),
    Assert(Expr, Option<Expr>),
    Print(Vec<Expr>),
    Units(String),
    Set(String, Expr),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub k: StmtK,
    pub pos: Pos,
    /// Source text of the statement (for messages).
    pub text: String,
}

pub const KEYWORDS: [&str; 17] =
    ["let", "part", "fn", "assert", "print", "units", "set", "if", "then", "else", "for", "in", "and", "or", "not", "true", "false"];

pub fn parse(toks: &[Token], src: &str) -> Result<Vec<Stmt>, Error> {
    let lines: Vec<&str> = src.lines().collect();
    let mut p = P { t: toks, i: 0 };
    let mut out = Vec::new();
    loop {
        while p.peek() == &Tok::Newline || p.peek() == &Tok::P(";") {
            p.i += 1;
        }
        if p.peek() == &Tok::Eof {
            break;
        }
        let start = p.tok().clone();
        let k = p.stmt()?;
        let endline = p.t[p.i.saturating_sub(1)].line;
        match p.peek() {
            Tok::Newline | Tok::Eof | Tok::P(";") => {}
            _ => {
                let t = p.tok();
                return Err(Error::tok(t, format!("unexpected {} after the end of the statement", describe(&t.t)))
                    .hint("put each statement on its own line or separate statements with `;`"));
            }
        }
        let text = (start.line..=endline).filter_map(|l| lines.get(l as usize - 1)).map(|s| s.trim()).collect::<Vec<_>>().join(" ");
        out.push(Stmt { k, pos: Pos { line: start.line, col: start.col, len: start.len }, text });
    }
    Ok(out)
}

pub fn describe(t: &Tok) -> String {
    match t {
        Tok::Num(v, u) => format!("number `{}{}`", v, u.clone().unwrap_or_default()),
        Tok::Ident(s) => format!("`{}`", s),
        Tok::Str(s) => format!("string \"{}\"", s),
        Tok::P(p) => format!("`{}`", p),
        Tok::Newline => "end of line".into(),
        Tok::Eof => "end of script".into(),
    }
}

struct P<'a> {
    t: &'a [Token],
    i: usize,
}

impl P<'_> {
    fn tok(&self) -> &Token {
        &self.t[self.i.min(self.t.len() - 1)]
    }
    fn peek(&self) -> &Tok {
        &self.tok().t
    }
    fn peek_at(&self, k: usize) -> &Tok {
        &self.t[(self.i + k).min(self.t.len() - 1)].t
    }
    fn pos(&self) -> Pos {
        let t = self.tok();
        Pos { line: t.line, col: t.col, len: t.len }
    }
    fn is_p(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::P(x) if *x == p)
    }
    fn is_kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Ident(x) if x == k)
    }
    fn eat_p(&mut self, p: &str) -> bool {
        if self.is_p(p) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect_p(&mut self, p: &str, what: &str) -> Result<(), Error> {
        if self.eat_p(p) {
            Ok(())
        } else {
            let t = self.tok();
            Err(Error::tok(t, format!("expected `{}` {}, found {}", p, what, describe(&t.t))))
        }
    }
    fn ident(&mut self, what: &str) -> Result<String, Error> {
        match self.peek().clone() {
            Tok::Ident(s) if !KEYWORDS.contains(&s.as_str()) => {
                self.i += 1;
                Ok(s)
            }
            Tok::Ident(s) => Err(Error::tok(self.tok(), format!("`{}` is a keyword and cannot be used as {}", s, what)).hint("choose another name")),
            t => Err(Error::tok(self.tok(), format!("expected {}, found {}", what, describe(&t)))),
        }
    }

    fn stmt(&mut self) -> Result<StmtK, Error> {
        if let Tok::Ident(k) = self.peek().clone() {
            match k.as_str() {
                "let" | "part" => {
                    self.i += 1;
                    let name = self.ident("a name")?;
                    if !self.is_p("=") {
                        let t = self.tok();
                        return Err(Error::tok(t, format!("expected `=` after `{} {}`", k, name)).hint(format!("write `{} {} = <expression>`", k, name)));
                    }
                    self.i += 1;
                    let e = self.expr()?;
                    return Ok(if k == "let" { StmtK::Let(name, e) } else { StmtK::Part(name, e) });
                }
                "fn" => {
                    self.i += 1;
                    let name = self.ident("a function name")?;
                    self.expect_p("(", "after the function name")?;
                    let mut params = Vec::new();
                    while !self.is_p(")") {
                        let pn = self.ident("a parameter name")?;
                        let default = if self.eat_p("=") { Some(self.expr()?) } else { None };
                        params.push(Param { name: pn, default });
                        if !self.eat_p(",") {
                            break;
                        }
                    }
                    self.expect_p(")", "to close the parameter list")?;
                    self.expect_p("=", "before the function body (`fn name(a, b) = expression`)")?;
                    let body = self.expr()?;
                    return Ok(StmtK::Fn(name, Rc::new(params), Rc::new(body)));
                }
                "assert" => {
                    self.i += 1;
                    let e = self.expr()?;
                    let msg = if self.eat_p(",") { Some(self.expr()?) } else { None };
                    return Ok(StmtK::Assert(e, msg));
                }
                "print" => {
                    self.i += 1;
                    let mut v = vec![self.expr()?];
                    while self.eat_p(",") {
                        v.push(self.expr()?);
                    }
                    return Ok(StmtK::Print(v));
                }
                "units" => {
                    self.i += 1;
                    let u = self.ident("a unit (mm, cm, m or in)")?;
                    return Ok(StmtK::Units(u));
                }
                "set" => {
                    self.i += 1;
                    let n = self.ident("a setting name")?;
                    self.expect_p("=", "after the setting name")?;
                    let e = self.expr()?;
                    return Ok(StmtK::Set(n, e));
                }
                _ => {
                    if !KEYWORDS.contains(&k.as_str()) && self.peek_at(1) == &Tok::P("=") {
                        self.i += 2;
                        let e = self.expr()?;
                        return Ok(StmtK::Assign(k, e));
                    }
                }
            }
        }
        Ok(StmtK::Expr(self.expr()?))
    }

    pub fn expr(&mut self) -> Result<Expr, Error> {
        if self.is_kw("if") {
            let pos = self.pos();
            self.i += 1;
            let c = self.expr()?;
            if !self.is_kw("then") {
                return Err(Error::tok(self.tok(), "expected `then` in `if ... then ... else ...`"));
            }
            self.i += 1;
            let a = self.expr()?;
            if !self.is_kw("else") {
                return Err(Error::tok(self.tok(), "expected `else`: an `if` expression needs both branches").hint("write `if cond then a else b`"));
            }
            self.i += 1;
            let b = self.expr()?;
            return Ok(Expr { k: ExprK::If(Box::new(c), Box::new(a), Box::new(b)), pos });
        }
        self.or()
    }
    fn bin(&self, op: BinOp, a: Expr, b: Expr, pos: Pos) -> Expr {
        Expr { k: ExprK::Bin(op, Box::new(a), Box::new(b)), pos }
    }
    fn or(&mut self) -> Result<Expr, Error> {
        let mut a = self.and()?;
        while self.is_kw("or") || self.is_p("|") {
            let pos = self.pos();
            self.i += 1;
            let b = self.and()?;
            a = self.bin(BinOp::Or, a, b, pos);
        }
        Ok(a)
    }
    fn and(&mut self) -> Result<Expr, Error> {
        let mut a = self.not()?;
        while self.is_kw("and") {
            let pos = self.pos();
            self.i += 1;
            let b = self.not()?;
            a = self.bin(BinOp::And, a, b, pos);
        }
        Ok(a)
    }
    fn not(&mut self) -> Result<Expr, Error> {
        if self.is_kw("not") || self.is_p("!") {
            let pos = self.pos();
            self.i += 1;
            let e = self.not()?;
            return Ok(Expr { k: ExprK::Not(Box::new(e)), pos });
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Expr, Error> {
        let a = self.range()?;
        let op = match self.peek() {
            Tok::P("<") => BinOp::Lt,
            Tok::P("<=") => BinOp::Le,
            Tok::P(">") => BinOp::Gt,
            Tok::P(">=") => BinOp::Ge,
            Tok::P("==") => BinOp::Eq,
            Tok::P("!=") => BinOp::Ne,
            Tok::P("=") => {
                return Err(Error::tok(self.tok(), "`=` is assignment; use `==` to compare").hint("write `a == b`"));
            }
            _ => return Ok(a),
        };
        let pos = self.pos();
        self.i += 1;
        let b = self.range()?;
        if matches!(self.peek(), Tok::P("<" | "<=" | ">" | ">=" | "==" | "!=")) {
            return Err(Error::tok(self.tok(), "comparisons cannot be chained").hint("write `a < b and b < c`"));
        }
        Ok(self.bin(op, a, b, pos))
    }
    fn range(&mut self) -> Result<Expr, Error> {
        let a = self.sum()?;
        if self.is_p("..") {
            let pos = self.pos();
            self.i += 1;
            let b = self.sum()?;
            return Ok(self.bin(BinOp::Range, a, b, pos));
        }
        Ok(a)
    }
    fn sum(&mut self) -> Result<Expr, Error> {
        let mut a = self.term()?;
        loop {
            let op = match self.peek() {
                Tok::P("+") => BinOp::Add,
                Tok::P("-") => BinOp::Sub,
                _ => return Ok(a),
            };
            let pos = self.pos();
            self.i += 1;
            let b = self.term()?;
            a = self.bin(op, a, b, pos);
        }
    }
    fn term(&mut self) -> Result<Expr, Error> {
        let mut a = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::P("*") => BinOp::Mul,
                Tok::P("/") => BinOp::Div,
                Tok::P("%") => BinOp::Mod,
                Tok::P("&") => BinOp::Inter,
                _ => return Ok(a),
            };
            let pos = self.pos();
            self.i += 1;
            let b = self.unary()?;
            a = self.bin(op, a, b, pos);
        }
    }
    fn unary(&mut self) -> Result<Expr, Error> {
        if self.is_p("-") {
            let pos = self.pos();
            self.i += 1;
            let e = self.unary()?;
            return Ok(Expr { k: ExprK::Neg(Box::new(e)), pos });
        }
        if self.is_p("+") {
            self.i += 1;
            return self.unary();
        }
        self.power()
    }
    fn power(&mut self) -> Result<Expr, Error> {
        let a = self.postfix()?;
        if self.is_p("^") {
            let pos = self.pos();
            self.i += 1;
            let b = self.unary()?;
            return Ok(self.bin(BinOp::Pow, a, b, pos));
        }
        Ok(a)
    }
    fn args(&mut self) -> Result<Vec<Arg>, Error> {
        let mut v = Vec::new();
        let mut named = false;
        while !self.is_p(")") {
            if let (Tok::Ident(n), Tok::P("=")) = (self.peek().clone(), self.peek_at(1).clone()) {
                self.i += 2;
                let e = self.expr()?;
                v.push(Arg { name: Some(n), value: e });
                named = true;
            } else {
                if named {
                    return Err(Error::tok(self.tok(), "positional argument after a named argument").hint("put positional arguments first"));
                }
                let e = self.expr()?;
                v.push(Arg { name: None, value: e });
            }
            if !self.eat_p(",") {
                break;
            }
        }
        self.expect_p(")", "to close the argument list")?;
        Ok(v)
    }
    fn postfix(&mut self) -> Result<Expr, Error> {
        let mut e = self.primary()?;
        loop {
            if self.is_p(".") {
                self.i += 1;
                let pos = self.pos();
                let name = match self.peek().clone() {
                    Tok::Ident(s) => {
                        self.i += 1;
                        s
                    }
                    t => return Err(Error::tok(self.tok(), format!("expected a method or property name after `.`, found {}", describe(&t)))),
                };
                if self.eat_p("(") {
                    let a = self.args()?;
                    e = Expr { k: ExprK::Method(Box::new(e), name, a), pos };
                } else {
                    e = Expr { k: ExprK::Prop(Box::new(e), name), pos };
                }
            } else if self.is_p("[") {
                let pos = self.pos();
                self.i += 1;
                let ix = self.expr()?;
                self.expect_p("]", "to close the index")?;
                e = Expr { k: ExprK::Index(Box::new(e), Box::new(ix)), pos };
            } else {
                return Ok(e);
            }
        }
    }
    fn primary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        let t = self.peek().clone();
        match t {
            Tok::Num(v, u) => {
                self.i += 1;
                Ok(Expr { k: ExprK::Num(v, u), pos })
            }
            Tok::Str(s) => {
                self.i += 1;
                Ok(Expr { k: ExprK::Str(s), pos })
            }
            Tok::Ident(s) => {
                match s.as_str() {
                    "true" | "false" => {
                        self.i += 1;
                        return Ok(Expr { k: ExprK::Bool(s == "true"), pos });
                    }
                    "if" => return self.expr(),
                    _ => {}
                }
                if KEYWORDS.contains(&s.as_str()) {
                    return Err(Error::tok(self.tok(), format!("unexpected keyword `{}`", s)));
                }
                self.i += 1;
                if self.eat_p("(") {
                    let a = self.args()?;
                    return Ok(Expr { k: ExprK::Call(s, a), pos });
                }
                Ok(Expr { k: ExprK::Var(s), pos })
            }
            Tok::P("(") => {
                self.i += 1;
                let e = self.expr()?;
                self.expect_p(")", "to close the parenthesis")?;
                Ok(e)
            }
            Tok::P("[") => {
                self.i += 1;
                if self.is_kw("for") {
                    self.i += 1;
                    let mut gens = Vec::new();
                    loop {
                        let v = self.ident("a loop variable")?;
                        if !self.is_kw("in") {
                            return Err(Error::tok(self.tok(), "expected `in` in `[for x in list: ...]`"));
                        }
                        self.i += 1;
                        let src = self.expr()?;
                        gens.push((v, src));
                        if !self.eat_p(",") {
                            break;
                        }
                    }
                    let cond = if self.is_kw("if") {
                        self.i += 1;
                        Some(Box::new(self.expr()?))
                    } else {
                        None
                    };
                    self.expect_p(":", "before the body of the list comprehension")?;
                    let body = self.expr()?;
                    self.expect_p("]", "to close the list comprehension")?;
                    return Ok(Expr { k: ExprK::Comp(gens, cond, Box::new(body)), pos });
                }
                let mut v = Vec::new();
                while !self.is_p("]") {
                    v.push(self.expr()?);
                    if !self.eat_p(",") {
                        break;
                    }
                }
                self.expect_p("]", "to close the list")?;
                Ok(Expr { k: ExprK::List(v), pos })
            }
            t => Err(Error::tok(self.tok(), format!("expected a value, found {}", describe(&t)))),
        }
    }
}

/// Parse a single expression (used by the JSON graph format).
pub fn parse_expr(src: &str) -> Result<Expr, Error> {
    let toks = super::lex::lex(src)?;
    let mut p = P { t: &toks, i: 0 };
    while p.peek() == &Tok::Newline {
        p.i += 1;
    }
    let e = p.expr()?;
    while p.peek() == &Tok::Newline {
        p.i += 1;
    }
    if p.peek() != &Tok::Eof {
        let t = p.tok();
        return Err(Error::tok(t, format!("unexpected {} after the expression", describe(&t.t))));
    }
    Ok(e)
}

/// Set every position in an expression to one line (JSON node number).
pub fn relocate(e: &mut Expr, line: u32) {
    e.pos = Pos { line, col: 1, len: 1 };
    match &mut e.k {
        ExprK::List(v) => v.iter_mut().for_each(|x| relocate(x, line)),
        ExprK::Comp(g, c, b) => {
            g.iter_mut().for_each(|(_, x)| relocate(x, line));
            if let Some(c) = c {
                relocate(c, line);
            }
            relocate(b, line);
        }
        ExprK::Neg(a) | ExprK::Not(a) | ExprK::Prop(a, _) => relocate(a, line),
        ExprK::Bin(_, a, b) | ExprK::Index(a, b) => {
            relocate(a, line);
            relocate(b, line);
        }
        ExprK::If(a, b, c) => {
            relocate(a, line);
            relocate(b, line);
            relocate(c, line);
        }
        ExprK::Call(_, args) => args.iter_mut().for_each(|a| relocate(&mut a.value, line)),
        ExprK::Method(r, _, args) => {
            relocate(r, line);
            args.iter_mut().for_each(|a| relocate(&mut a.value, line));
        }
        _ => {}
    }
}
