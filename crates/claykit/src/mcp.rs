//! Model Context Protocol message handling (JSON-RPC 2.0), shared by the
//! native `claykit mcp` server and the WebAssembly build. Five tools with
//! small schemas: run, render, lint, spec, inspect. File access goes through
//! the [`McpHost`], so this module does no I/O itself.

use crate::api::{self, ImageOpts};
use crate::json::Json;
use crate::lang;

/// File access for the MCP tools: reading imports and meshes, writing outputs.
pub trait McpHost: lang::Host {
    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), String>;
}

fn schema(props: Json, required: &[&str]) -> Json {
    Json::obj().with("type", "object").with("properties", props).with("required", required.iter().map(|s| s.to_string()).collect::<Vec<String>>())
}

fn prop(t: &str, d: &str) -> Json {
    Json::obj().with("type", t).with("description", d)
}

fn tools() -> Json {
    let src = prop("string", "claykit script (or JSON graph); see the spec tool");
    Json::Arr(vec![
        Json::obj()
            .with("name", "run")
            .with("description", "Evaluate a claykit model. Returns parts with volume, size, closed/manifold status and assert results. Optionally writes files (.stl .obj .glb .3mf .step .png .svg).")
            .with(
                "inputSchema",
                schema(
                    Json::obj().with("source", src.clone()).with("outputs", Json::obj().with("type", "array").with("items", Json::obj().with("type", "string")).with("description", "file paths to write")),
                    &["source"],
                ),
            ),
        Json::obj()
            .with("name", "render")
            .with("description", "Render a claykit model to a PNG preview image.")
            .with(
                "inputSchema",
                schema(
                    Json::obj().with("source", src.clone()).with("view", prop("string", "iso (default), front, back, left, right, top, bottom, or 4 for a 2x2 sheet")),
                    &["source"],
                ),
            ),
        Json::obj().with("name", "lint").with("description", "Check a claykit script: static checks, then evaluation errors and overlapping, nested or duplicate parts. Returns `clean` when there is nothing to fix.").with("inputSchema", schema(Json::obj().with("source", src), &["source"])),
        Json::obj().with("name", "spec").with("description", "The claykit language reference (short).").with("inputSchema", schema(Json::obj(), &[])),
        Json::obj()
            .with("name", "inspect")
            .with("description", "Check a mesh file (.stl .obj .glb): closed/manifold, volume, size.")
            .with("inputSchema", schema(Json::obj().with("path", prop("string", "mesh file path")), &["path"])),
    ])
}

/// `&dyn McpHost` as a `lang::Host`.
struct Up<'a>(&'a dyn McpHost);

impl lang::Host for Up<'_> {
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        self.0.read_file(path)
    }
}

fn text(s: &str) -> Json {
    Json::obj().with("type", "text").with("text", s)
}

pub fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

fn eval(src: &str, host: &dyn McpHost) -> Result<lang::Model, String> {
    let run = api::evaluate(src, &Up(host));
    match run.result {
        Ok(m) => Ok(m),
        Err(e) => {
            let mut s: String = run.prints.iter().map(|p| p.clone() + "\n").collect();
            s += &e.render(src);
            Err(s)
        }
    }
}

/// Returns (content, is_error).
fn call(name: &str, args: &Json, host: &dyn McpHost) -> (Vec<Json>, bool) {
    let arg = |k: &str| args.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    let need_src = || arg("source").ok_or_else(|| "missing `source`".to_string());
    let res: Result<Vec<Json>, String> = match name {
        "spec" => Ok(vec![text(lang::spec::SPEC)]),
        "lint" => need_src().map(|src| {
            let found = api::lint(&src, &Up(host));
            let s: String = found
                .iter()
                .map(|l| {
                    l.render()
                        + "
"
                })
                .collect();
            vec![text(if s.is_empty() { "clean" } else { &s })]
        }),
        "run" => need_src().and_then(|src| {
            let m = eval(&src, host)?;
            let mut s: String = m.prints.iter().map(|p| p.clone() + "\n").collect();
            s += &api::model_text(&m);
            if let Some(outs) = args.get("outputs").and_then(|o| o.as_arr()) {
                let mut files = Vec::new();
                for o in outs {
                    let p = o.as_str().ok_or("outputs must be strings")?;
                    files.push((p.to_string(), api::output(&m, &api::ext_of(p), &ImageOpts::default(), "model").map_err(|e| format!("{}: {}", p, e))?));
                }
                for (p, b) in &files {
                    host.write_file(p, b)?;
                    s += &format!("wrote {} ({} bytes)\n", p, b.len());
                }
            }
            Ok(vec![text(&s)])
        }),
        "render" => need_src().and_then(|src| {
            let m = eval(&src, host)?;
            let view = arg("view").unwrap_or_else(|| "iso".into());
            let o = ImageOpts { w: 640, h: 480, view, edges: true };
            let png = crate::render::png(&api::image(&m, &o)?);
            Ok(vec![Json::obj().with("type", "image").with("data", b64(&png)).with("mimeType", "image/png"), text(&api::model_text(&m))])
        }),
        "inspect" => arg("path").ok_or_else(|| "missing `path`".to_string()).and_then(|p| {
            let bytes = host.read_file(&p)?;
            let mesh = crate::io::import_in(&bytes, &api::ext_of(&p), 1.0)?;
            let r = mesh.report();
            let sz = mesh.bbox().size();
            Ok(vec![text(&format!(
                "{} triangles, {}, volume {}, size {} x {} x {}\n",
                r.triangles,
                if r.is_solid() { format!("closed (genus {})", r.genus()) } else { format!("not closed: {}", r.problems()) },
                crate::util::fmt_sig(r.volume, 6),
                crate::util::fmt_sig(sz[0], 6),
                crate::util::fmt_sig(sz[1], 6),
                crate::util::fmt_sig(sz[2], 6)
            ))])
        }),
        _ => Err(format!("unknown tool `{}`", name)),
    };
    match res {
        Ok(c) => (c, false),
        Err(e) => (vec![text(&e)], true),
    }
}

/// Handle one JSON-RPC message; None for notifications.
pub fn handle(msg: &str, host: &dyn McpHost) -> Option<String> {
    let req = match Json::parse(msg) {
        Ok(j) => j,
        Err(e) => {
            let r = Json::obj().with("jsonrpc", "2.0").with("id", Json::Null).with("error", Json::obj().with("code", -32700i64).with("message", e));
            return Some(r.to_string());
        }
    };
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(Json::obj);
    let result = match method {
        "initialize" => {
            let pv = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18").to_string();
            Ok(Json::obj()
                .with("protocolVersion", pv)
                .with("capabilities", Json::obj().with("tools", Json::obj()))
                .with("serverInfo", Json::obj().with("name", "claykit").with("version", env!("CARGO_PKG_VERSION")))
                .with("instructions", "Model 3D parts with claykit scripts. Call `spec` once for the language, `lint` to check a script, `run` to evaluate and write files, `render` to look at the result."))
        }
        "ping" => Ok(Json::obj()),
        "tools/list" => Ok(Json::obj().with("tools", tools())),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(Json::obj);
            let (content, is_err) = call(name, &args, host);
            Ok(Json::obj().with("content", Json::Arr(content)).with("isError", is_err))
        }
        _ => Err((-32601i64, format!("method not found: {}", method))),
    };
    let r = match result {
        Ok(v) => Json::obj().with("jsonrpc", "2.0").with("id", id).with("result", v),
        Err((c, m)) => Json::obj().with("jsonrpc", "2.0").with("id", id).with("error", Json::obj().with("code", c).with("message", m)),
    };
    Some(r.to_string())
}
