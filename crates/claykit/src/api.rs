//! High-level entry points shared by the command line, the MCP server and the
//! WebAssembly build: evaluate a model, summarise it, produce output files.

use crate::json::Json;
use crate::lang::{self, Host, Model, Part};
use crate::render::{self, Item, Opts, View};
use crate::util::round_sig;

/// True when the source looks like a JSON operation graph.
pub fn is_json(src: &str) -> bool {
    src.trim_start().starts_with('{')
}

/// Evaluate a script or a JSON graph.
pub fn evaluate(src: &str, host: &dyn Host) -> lang::eval::Run {
    if is_json(src) {
        lang::run_json(src, host)
    } else {
        lang::run(src, host)
    }
}

fn r(v: f64) -> f64 {
    round_sig(v, 9)
}

pub fn part_json(p: &Part) -> Json {
    let rep = p.mesh.report();
    let bb = p.mesh.bbox();
    let mut j = Json::obj().with("name", p.name.as_str());
    if p.mesh.is_empty() {
        return j.with("empty", true);
    }
    j.push("volume", r(rep.volume));
    j.push("area", r(rep.area));
    j.push("bbox", Json::obj().with("min", bb.min.map(r)).with("max", bb.max.map(r)).with("size", bb.size().map(r)));
    j.push("triangles", rep.triangles);
    j.push("closed", rep.is_solid());
    j.push("pieces", rep.components);
    if rep.is_solid() {
        j.push("genus", rep.genus());
    } else {
        j.push("problems", rep.problems());
    }
    j
}

pub fn model_json(m: &Model) -> Json {
    let mut j = Json::obj().with("ok", true).with("units", m.unit.name());
    j.push("parts", Json::Arr(m.parts.iter().map(part_json).collect()));
    if !m.asserts.is_empty() {
        let passed = m.asserts.iter().filter(|a| a.passed).count();
        j.push("asserts", Json::obj().with("passed", passed).with("total", m.asserts.len()));
    }
    if !m.prints.is_empty() {
        j.push("prints", m.prints.clone());
    }
    if !m.warnings.is_empty() {
        j.push("warnings", m.warnings.clone());
    }
    j
}

fn n(v: f64) -> String {
    crate::util::fmt_sig(v, 6)
}

/// One line per part, then assert and warning summaries.
pub fn model_text(m: &Model) -> String {
    let u = m.unit.name();
    let mut s = String::new();
    for p in &m.parts {
        if p.mesh.is_empty() {
            s += &format!("part {}: empty\n", p.name);
            continue;
        }
        let rep = p.mesh.report();
        let sz = p.mesh.bbox().size();
        s += &format!(
            "part {}: volume {} {u}^3, size {} x {} x {} {u}, {} triangles, {}\n",
            p.name,
            n(rep.volume),
            n(sz[0]),
            n(sz[1]),
            n(sz[2]),
            rep.triangles,
            if rep.is_solid() {
                format!("closed (genus {}, {} piece{})", rep.genus(), rep.components, if rep.components == 1 { "" } else { "s" })
            } else {
                format!("NOT CLOSED: {}", rep.problems())
            },
        );
    }
    if !m.asserts.is_empty() {
        s += &format!("asserts: {} passed\n", m.asserts.len());
    }
    for w in &m.warnings {
        s += &format!("warning: {}\n", w);
    }
    s
}

/// Keep only the named parts (all parts when `names` is empty).
pub fn select(m: &Model, names: &[String]) -> Result<Model, String> {
    if names.is_empty() {
        return Ok(m.clone());
    }
    let mut out = m.clone();
    out.parts.clear();
    for nm in names {
        match m.parts.iter().find(|p| &p.name == nm) {
            Some(p) => out.parts.push(p.clone()),
            None => {
                let all: Vec<&str> = m.parts.iter().map(|p| p.name.as_str()).collect();
                return Err(format!("no part named `{}` (parts: {})", nm, all.join(", ")));
            }
        }
    }
    Ok(out)
}

/// Image options for PNG output.
#[derive(Clone, Debug)]
pub struct ImageOpts {
    pub w: u32,
    pub h: u32,
    /// A view name, or "4" for a 2x2 sheet.
    pub view: String,
    pub edges: bool,
}

impl Default for ImageOpts {
    fn default() -> ImageOpts {
        ImageOpts { w: 800, h: 600, view: "iso".into(), edges: true }
    }
}

pub fn items(m: &Model) -> Vec<Item<'_>> {
    m.parts.iter().map(|p| Item { mesh: &p.mesh, color: p.color }).collect()
}

pub fn image(m: &Model, o: &ImageOpts) -> Result<render::Image, String> {
    if o.w < 16 || o.h < 16 || o.w > 8192 || o.h > 8192 {
        return Err("image size must be between 16 and 8192 pixels".into());
    }
    let it = items(m);
    if o.view == "4" || o.view == "four" {
        return Ok(render::four_views(&it, o.w, o.h));
    }
    let view = View::parse(&o.view).ok_or_else(|| format!("unknown view `{}` (use iso, front, back, left, right, top, bottom or 4)", o.view))?;
    Ok(render::render(&it, &Opts { w: o.w, h: o.h, view, edges: o.edges, frame: None, ss: 2 }))
}

/// File bytes for an output path's extension.
pub fn output(m: &Model, ext: &str, img: &ImageOpts, title: &str) -> Result<Vec<u8>, String> {
    if m.parts.is_empty() {
        return Err("the model has no parts to write (define one with `part name = ...`)".into());
    }
    match ext {
        "png" => Ok(render::png(&image(m, img)?)),
        "svg" => Ok(crate::drawing::svg(m, title).into_bytes()),
        _ => crate::io::export(m, ext),
    }
}

/// Lower-case extension of a path.
pub fn ext_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, e)) => e.to_ascii_lowercase(),
        None => String::new(),
    }
}

/// Lint a script or JSON graph. Static checks first; when those are clean
/// the model is evaluated, and evaluation errors and problems between parts
/// (overlaps, parts inside parts, duplicates) are reported too. Empty when
/// everything is clean.
pub fn lint(src: &str, host: &dyn Host) -> Vec<lang::lint::Lint> {
    use lang::lint::Lint;
    let found = if is_json(src) {
        match lang::graph::to_program(src) {
            Ok(p) => lang::lint::lint_program(&p),
            Err(e) => vec![Lint { line: e.line, col: e.col, msg: e.msg, hint: e.hint }],
        }
    } else {
        lang::lint::lint(src)
    };
    if !found.is_empty() {
        return found;
    }
    match evaluate(src, host).result {
        Ok(m) => m.assembly.into_iter().map(|(line, msg)| Lint { line: line.max(1), col: 1, msg, hint: None }).collect(),
        Err(e) => {
            let mut msg = e.msg;
            for n in &e.notes {
                msg.push_str("; ");
                msg.push_str(n.trim());
            }
            vec![Lint { line: e.line, col: e.col, msg, hint: e.hint }]
        }
    }
}

/// Lint findings as JSON: {"ok": bool, "findings": [{line, col, message, hint?}]}.
pub fn lint_json(found: &[lang::lint::Lint]) -> Json {
    let items: Vec<Json> = found
        .iter()
        .map(|l| {
            let mut o = Json::obj().with("line", l.line as usize).with("col", l.col as usize).with("message", l.msg.as_str());
            if let Some(h) = &l.hint {
                o.push("hint", h.as_str());
            }
            o
        })
        .collect();
    Json::obj().with("ok", found.is_empty()).with("findings", Json::Arr(items))
}
