//! Tokenizer for claykit scripts.

use super::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    /// Number with an optional unit suffix (`10mm`, `45deg`).
    Num(f64, Option<String>),
    Ident(String),
    Str(String),
    /// Punctuation or operator.
    P(&'static str),
    Newline,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub t: Tok,
    pub line: u32,
    pub col: u32,
    /// Length in characters (for error underlines).
    pub len: u32,
}

const PUNCT: [&str; 27] =
    ["..", "==", "!=", "<=", ">=", "(", ")", "[", "]", "{", "}", ",", ".", ":", ";", "=", "<", ">", "+", "-", "*", "/", "%", "^", "&", "|", "!"];

pub fn lex(src: &str) -> Result<Vec<Token>, Error> {
    let chars: Vec<char> = src.chars().collect();
    let mut out: Vec<Token> = Vec::new();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
    let mut depth: i32 = 0;
    while i < chars.len() {
        let c = chars[i];
        let (l0, c0) = (line, col);
        if c == '\n' {
            if depth == 0 {
                out.push(Token { t: Tok::Newline, line, col, len: 1 });
            }
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            col += 1;
            continue;
        }
        if c == '#' || (c == '/' && chars.get(i + 1) == Some(&'/')) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let st = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            if i < chars.len() && chars[i] == '.' && chars.get(i + 1) != Some(&'.') {
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let text: String = chars[st..i].iter().collect();
            let v: f64 = text.parse().map_err(|_| Error::at(l0, c0, format!("invalid number `{}`", text)).len((i - st) as u32))?;
            let ust = i;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            let unit = if i > ust { Some(chars[ust..i].iter().collect::<String>()) } else { None };
            let len = (i - st) as u32;
            col += len;
            out.push(Token { t: Tok::Num(v, unit), line: l0, col: c0, len });
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let st = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let s: String = chars[st..i].iter().collect();
            let len = (i - st) as u32;
            col += len;
            out.push(Token { t: Tok::Ident(s), line: l0, col: c0, len });
            continue;
        }
        if c == '"' || c == '\'' {
            let q = c;
            i += 1;
            col += 1;
            let mut s = String::new();
            loop {
                match chars.get(i) {
                    None | Some('\n') => {
                        return Err(Error::at(l0, c0, "unterminated string").hint("close the string with a matching quote"));
                    }
                    Some(&ch) if ch == q => {
                        i += 1;
                        col += 1;
                        break;
                    }
                    Some('\\') => {
                        let e = chars.get(i + 1).copied().unwrap_or(' ');
                        s.push(match e {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                        i += 2;
                        col += 2;
                    }
                    Some(&ch) => {
                        s.push(ch);
                        i += 1;
                        col += 1;
                    }
                }
            }
            out.push(Token { t: Tok::Str(s), line: l0, col: c0, len: col - c0 });
            continue;
        }
        let mut matched = None;
        for p in PUNCT {
            let pc: Vec<char> = p.chars().collect();
            if chars[i..].starts_with(&pc) {
                matched = Some(p);
                break;
            }
        }
        match matched {
            Some(p) => {
                match p {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth = (depth - 1).max(0),
                    _ => {}
                }
                let n = p.chars().count();
                i += n;
                col += n as u32;
                out.push(Token { t: Tok::P(p), line: l0, col: c0, len: n as u32 });
            }
            None => {
                return Err(Error::at(l0, c0, format!("unexpected character `{}`", c)));
            }
        }
    }
    out.push(Token { t: Tok::Newline, line, col, len: 1 });
    out.push(Token { t: Tok::Eof, line, col, len: 1 });
    // Join continuation lines: a newline is dropped when the previous token
    // cannot end a statement or the next line starts with an operator or `.`.
    let mut res: Vec<Token> = Vec::with_capacity(out.len());
    for k in 0..out.len() {
        if out[k].t == Tok::Newline {
            let prev_cont = matches!(
                res.last().map(|t| &t.t),
                Some(Tok::P("+" | "-" | "*" | "/" | "%" | "^" | "&" | "|" | "," | "=" | "==" | "!=" | "<" | ">" | "<=" | ">=" | ".." | ":" | "."))
            ) || matches!(res.last().map(|t| &t.t), Some(Tok::Ident(s)) if matches!(s.as_str(), "and" | "or" | "not" | "then" | "else"));
            let mut j = k + 1;
            while j < out.len() && out[j].t == Tok::Newline {
                j += 1;
            }
            let next_cont = j < out.len()
                && (matches!(&out[j].t, Tok::P("." | "+" | "-" | "*" | "/" | "&" | "|" | "^" | "%"))
                    || matches!(&out[j].t, Tok::Ident(s) if matches!(s.as_str(), "and" | "or" | "then" | "else")));
            if prev_cont || next_cont || matches!(res.last().map(|t| &t.t), None | Some(Tok::Newline)) {
                continue;
            }
        }
        res.push(out[k].clone());
    }
    if res.last().map(|t| &t.t) != Some(&Tok::Eof) {
        res.push(Token { t: Tok::Eof, line, col, len: 1 });
    }
    Ok(res)
}
