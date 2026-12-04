//! The claykit script language: parsing, evaluation, errors.
//!
//! Evaluation is transactional: `run` either returns a complete [`Model`]
//! or an [`Error`]; nothing is produced halfway.

pub mod assembly;
pub mod builtins;
pub mod eval;
pub mod graph;
pub mod lex;
pub mod lint;
pub mod parse;
pub mod spec;
pub mod value;

use crate::json::Json;
use crate::mesh::Mesh;

pub use eval::{run, run_json, Host, NoHost};

/// A script error with position, cause and an optional fix hint.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub line: u32,
    pub col: u32,
    pub len: u32,
    pub msg: String,
    pub hint: Option<String>,
    /// Extra lines (for example every failed assertion).
    pub notes: Vec<String>,
    /// Names of the parts involved, if any.
    pub parts: Vec<String>,
    /// True when positions refer to nodes of a JSON graph instead of lines.
    pub json: bool,
}

impl Error {
    pub fn at(line: u32, col: u32, msg: impl Into<String>) -> Error {
        Error { line, col, len: 1, msg: msg.into(), hint: None, notes: Vec::new(), parts: Vec::new(), json: false }
    }
    pub fn tok(t: &lex::Token, msg: impl Into<String>) -> Error {
        Error::at(t.line, t.col, msg).len(t.len)
    }
    pub fn pos(p: parse::Pos, msg: impl Into<String>) -> Error {
        Error::at(p.line, p.col, msg).len(p.len)
    }
    pub fn len(mut self, n: u32) -> Error {
        self.len = n.max(1);
        self
    }
    pub fn hint(mut self, h: impl Into<String>) -> Error {
        self.hint = Some(h.into());
        self
    }
    pub fn note(mut self, n: impl Into<String>) -> Error {
        self.notes.push(n.into());
        self
    }
    pub fn part(mut self, p: &str) -> Error {
        if !p.is_empty() && !self.parts.iter().any(|x| x == p) {
            self.parts.push(p.to_string());
        }
        self
    }

    /// Human-readable rendering with the offending source line underlined.
    pub fn render(&self, src: &str) -> String {
        let mut s = String::new();
        if self.json {
            s += &format!("error (node {}): {}\n", self.line, self.msg);
        } else {
            s += &format!("error (line {}, col {}): {}\n", self.line, self.col, self.msg);
            if let Some(l) = src.lines().nth(self.line.saturating_sub(1) as usize) {
                let num = format!("{}", self.line);
                s += &format!("  {} | {}\n", num, l);
                let pad: String = l.chars().take(self.col.saturating_sub(1) as usize).map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
                s += &format!("  {} | {}{}\n", " ".repeat(num.len()), pad, "^".repeat(self.len as usize));
            }
        }
        for n in &self.notes {
            s += &format!("  {}\n", n);
        }
        if let Some(h) = &self.hint {
            s += &format!("  hint: {}\n", h);
        }
        s
    }

    pub fn to_json(&self) -> Json {
        let mut j = Json::obj().with(if self.json { "node" } else { "line" }, self.line as usize);
        if !self.json {
            j.push("col", self.col as usize);
        }
        j.push("message", self.msg.as_str());
        if let Some(h) = &self.hint {
            j.push("hint", h.as_str());
        }
        if !self.notes.is_empty() {
            j.push("notes", self.notes.clone());
        }
        if !self.parts.is_empty() {
            j.push("parts", self.parts.clone());
        }
        j
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.json {
            write!(f, "node {}: {}", self.line, self.msg)
        } else {
            write!(f, "line {}, col {}: {}", self.line, self.col, self.msg)
        }
    }
}

/// Length unit of a model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit {
    Mm,
    Cm,
    M,
    In,
}

impl Unit {
    pub fn parse(s: &str) -> Option<Unit> {
        match s {
            "mm" => Some(Unit::Mm),
            "cm" => Some(Unit::Cm),
            "m" => Some(Unit::M),
            "in" | "inch" => Some(Unit::In),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Unit::Mm => "mm",
            Unit::Cm => "cm",
            Unit::M => "m",
            Unit::In => "in",
        }
    }
    /// Size of one unit in millimetres.
    pub fn mm(self) -> f64 {
        match self {
            Unit::Mm => 1.0,
            Unit::Cm => 10.0,
            Unit::M => 1000.0,
            Unit::In => 25.4,
        }
    }
}

/// One output solid.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub mesh: Mesh,
    /// Linear-light RGB is derived from this sRGB colour when exporting.
    pub color: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct AssertResult {
    pub line: u32,
    pub text: String,
    pub passed: bool,
}

/// The result of evaluating a script.
#[derive(Clone, Debug)]
pub struct Model {
    pub unit: Unit,
    pub parts: Vec<Part>,
    pub prints: Vec<String>,
    pub asserts: Vec<AssertResult>,
    pub warnings: Vec<String>,
    /// Problems between output parts, with the line they are reported on
    /// (also included in `warnings`).
    pub assembly: Vec<assembly::Finding>,
}

impl Model {
    /// All parts merged into one mesh (not unioned).
    pub fn merged(&self) -> Mesh {
        let mut m = Mesh::new();
        for p in &self.parts {
            m.append(&p.mesh);
        }
        m
    }
}
