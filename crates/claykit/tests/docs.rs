//! Every ```clay code block in the documentation must run without errors
//! and produce only closed solids, and lint must be silent on it.

use claykit::api;
use claykit::lang::eval::NoHost;
use std::path::Path;

fn blocks(file: &str) -> Vec<(usize, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
    let mut out = Vec::new();
    let mut cur: Option<(usize, String)> = None;
    for (i, line) in text.lines().enumerate() {
        match &mut cur {
            None if line.trim_start() == "```clay" => cur = Some((i + 1, String::new())),
            Some((start, body)) if line.trim_start() == "```" => {
                out.push((*start, std::mem::take(body)));
                cur = None;
            }
            Some((_, body)) => {
                body.push_str(line);
                body.push('\n');
            }
            None => {}
        }
    }
    assert!(cur.is_none(), "{}: unterminated code block", file);
    out
}

fn check(file: &str) -> usize {
    let bs = blocks(file);
    for (line, src) in &bs {
        let run = api::evaluate(src, &NoHost);
        let m = run.result.unwrap_or_else(|e| panic!("{} block at line {}:\n{}", file, line, e.render(src)));
        assert!(!m.parts.is_empty(), "{} block at line {} makes no part", file, line);
        for p in &m.parts {
            assert!(p.mesh.report().is_solid(), "{} block at line {}: part {}", file, line, p.name);
        }
        let l = claykit::lang::lint::lint(src);
        assert!(l.is_empty(), "{} block at line {}: lint {:?}", file, line, l.iter().map(|x| &x.msg).collect::<Vec<_>>());
    }
    bs.len()
}

#[test]
fn readme_examples_run() {
    assert!(check("README.md") >= 2);
}

#[test]
fn skill_examples_run() {
    assert!(check("SKILL.md") >= 2);
}
