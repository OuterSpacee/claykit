//! WebAssembly build of claykit with a small C-style interface (no
//! JavaScript glue generator needed). Strings and bytes cross the boundary
//! as (pointer, length) pairs in linear memory.
//!
//! Every call that returns data returns a pointer to a result block:
//! `[status: u8][len: u32 little endian][data: len bytes]`, where status 0
//! means success and 1 means `data` is a UTF-8 JSON error. The caller frees
//! the block with `ck_free_result`.

use claykit::api::{self, ImageOpts};
use claykit::json::Json;
use claykit::lang::{self, Host, Model};
use std::cell::RefCell;

thread_local! {
    static MODEL: RefCell<Option<Model>> = const { RefCell::new(None) };
    static FILES: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    static WRITES: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

/// Files registered from JavaScript with `ck_add_file` (for `import()`).
struct Registered;

impl Host for Registered {
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        FILES
            .with(|f| f.borrow().iter().find(|(n, _)| n == path).map(|(_, b)| b.clone()))
            .ok_or_else(|| format!("file `{}` was not provided to the WebAssembly module", path))
    }
}

/// MCP tools write files through the host: here they are queued for
/// JavaScript to write (see `ck_mcp_writes`).
impl claykit::mcp::McpHost for Registered {
    fn write_file(&self, path: &str, data: &[u8]) -> Result<(), String> {
        WRITES.with(|w| w.borrow_mut().push((path.to_string(), data.to_vec())));
        Ok(())
    }
}

#[no_mangle]
pub extern "C" fn ck_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `ck_alloc(len)`.
#[no_mangle]
pub unsafe extern "C" fn ck_free(ptr: *mut u8, len: usize) {
    drop(Vec::from_raw_parts(ptr, 0, len.max(1)));
}

fn block(status: u8, data: &[u8]) -> *mut u8 {
    let mut v = Vec::with_capacity(5 + data.len());
    v.push(status);
    v.extend_from_slice(&(data.len() as u32).to_le_bytes());
    v.extend_from_slice(data);
    let mut b = v.into_boxed_slice();
    let p = b.as_mut_ptr();
    std::mem::forget(b);
    p
}

/// # Safety
/// `ptr` must be a result block returned by this module.
#[no_mangle]
pub unsafe extern "C" fn ck_free_result(ptr: *mut u8) {
    let len = u32::from_le_bytes([*ptr.add(1), *ptr.add(2), *ptr.add(3), *ptr.add(4)]) as usize;
    drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, 5 + len)));
}

unsafe fn text<'a>(ptr: *const u8, len: usize) -> &'a str {
    if len == 0 {
        return "";
    }
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).unwrap_or("")
}

fn err(msg: &str) -> *mut u8 {
    block(1, Json::obj().with("ok", false).with("error", Json::obj().with("message", msg)).to_string().as_bytes())
}

/// Register a file that scripts may `import("name")`.
///
/// # Safety
/// Pointers must be valid for the given lengths.
#[no_mangle]
pub unsafe extern "C" fn ck_add_file(name: *const u8, name_len: usize, data: *const u8, data_len: usize) {
    let n = text(name, name_len).to_string();
    let d = if data_len == 0 { Vec::new() } else { std::slice::from_raw_parts(data, data_len).to_vec() };
    FILES.with(|f| {
        let mut f = f.borrow_mut();
        f.retain(|(k, _)| k != &n);
        f.push((n, d));
    });
}

/// Evaluate a script or JSON graph and keep the model for later output.
/// Returns the model summary as JSON (or an error with line and column).
///
/// # Safety
/// `src` must be valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn ck_eval(src: *const u8, len: usize) -> *mut u8 {
    let s = text(src, len);
    let run = api::evaluate(s, &Registered);
    match run.result {
        Ok(m) => {
            let mut j = api::model_json(&m);
            j.push("text", api::model_text(&m));
            MODEL.with(|c| *c.borrow_mut() = Some(m));
            block(0, j.to_string().as_bytes())
        }
        Err(e) => {
            MODEL.with(|c| *c.borrow_mut() = None);
            let j = Json::obj().with("ok", false).with("error", e.to_json()).with("prints", run.prints).with("text", e.render(s));
            block(1, j.to_string().as_bytes())
        }
    }
}

/// Load a mesh file (stl, obj, glb) as the current model.
///
/// # Safety
/// Pointers must be valid for the given lengths.
#[no_mangle]
pub unsafe extern "C" fn ck_load_mesh(data: *const u8, len: usize, ext: *const u8, ext_len: usize, repair: u32) -> *mut u8 {
    let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data, len) };
    match claykit::io::import_in(bytes, &text(ext, ext_len).to_ascii_lowercase(), 1.0) {
        Ok(mut mesh) => {
            let mut warnings = Vec::new();
            if repair != 0 {
                let (m2, notes) = claykit::ops::repair(&mesh);
                mesh = m2;
                warnings = notes;
            }
            let m = Model {
                unit: lang::Unit::Mm,
                parts: vec![lang::Part { name: "mesh".into(), mesh, color: [0.72, 0.74, 0.78] }],
                prints: vec![],
                asserts: vec![],
                warnings,
                assembly: Vec::new(),
            };
            let mut j = api::model_json(&m);
            j.push("text", api::model_text(&m));
            MODEL.with(|c| *c.borrow_mut() = Some(m));
            block(0, j.to_string().as_bytes())
        }
        Err(e) => err(&e),
    }
}

fn opts_from(j: &Json) -> ImageOpts {
    let mut o = ImageOpts::default();
    if let Some(w) = j.get("width").and_then(|v| v.as_f64()) {
        o.w = w as u32;
    }
    if let Some(h) = j.get("height").and_then(|v| v.as_f64()) {
        o.h = h as u32;
    }
    if let Some(v) = j.get("view").and_then(|v| v.as_str()) {
        o.view = v.to_string();
    }
    if let Some(e) = j.get("edges").and_then(|v| v.as_bool()) {
        o.edges = e;
    }
    o
}

fn with_model(f: impl FnOnce(&Model) -> Result<Vec<u8>, String>) -> *mut u8 {
    MODEL.with(|c| match c.borrow().as_ref() {
        Some(m) => match f(m) {
            Ok(b) => block(0, &b),
            Err(e) => err(&e),
        },
        None => err("no model: call ck_eval first"),
    })
}

/// File bytes of the current model: ext is stl, obj, glb, 3mf, step, png or
/// svg; opts is JSON such as {"view": "iso", "width": 800, "height": 600,
/// "parts": ["a"], "title": "name"}.
///
/// # Safety
/// Pointers must be valid for the given lengths.
#[no_mangle]
pub unsafe extern "C" fn ck_output(ext: *const u8, ext_len: usize, opts: *const u8, opts_len: usize) -> *mut u8 {
    let ext = text(ext, ext_len).to_ascii_lowercase();
    let o = Json::parse(text(opts, opts_len)).unwrap_or_else(|_| Json::obj());
    with_model(|m| {
        let names: Vec<String> =
            o.get("parts").and_then(|p| p.as_arr()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let m = api::select(m, &names)?;
        let title = o.get("title").and_then(|t| t.as_str()).unwrap_or("model");
        api::output(&m, &ext, &opts_from(&o), title)
    })
}

/// One turntable frame (PNG) of the current model, or with `index` =
/// `count` the whole turntable as an animated PNG.
#[no_mangle]
pub extern "C" fn ck_turntable(index: u32, count: u32, width: u32, height: u32, elevation: f64, delay_ms: u32) -> *mut u8 {
    with_model(|m| {
        if count == 0 || count > 720 || width < 16 || height < 16 || width > 4096 || height > 4096 {
            return Err("bad turntable parameters".into());
        }
        let items = api::items(m);
        if index >= count {
            let frames = claykit::render::turntable(&items, count as usize, width, height, elevation);
            return Ok(claykit::render::apng(&frames, delay_ms.min(65535) as u16));
        }
        // Render one frame with the same framing as the full turntable.
        let bb = claykit::render::items_bbox(&items);
        let r = if bb.is_empty() { 1.0 } else { bb.diag() / 2.0 };
        let c = if bb.is_empty() { [0.0; 3] } else { bb.center() };
        let az = 360.0 * index as f64 / count as f64;
        let o = claykit::render::Opts { w: width, h: height, view: claykit::render::View::Orbit(az, elevation), edges: true, frame: Some((c, r)), ss: 2 };
        Ok(claykit::render::png(&claykit::render::render(&items, &o)))
    })
}

/// Lint a script (static checks, then evaluation and part overlaps):
/// JSON {"ok": bool, "findings": [...]}.
///
/// # Safety
/// `src` must be valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn ck_lint(src: *const u8, len: usize) -> *mut u8 {
    let s = text(src, len);
    let found = api::lint(s, &Registered);
    block(0, api::lint_json(&found).to_string().as_bytes())
}

/// Convert a script to a JSON graph.
///
/// # Safety
/// `src` must be valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn ck_to_json(src: *const u8, len: usize) -> *mut u8 {
    let s = text(src, len);
    match lang::graph::from_script(s) {
        Ok(j) => block(0, j.to_string().as_bytes()),
        Err(e) => block(1, Json::obj().with("ok", false).with("error", e.to_json()).with("text", e.render(s)).to_string().as_bytes()),
    }
}

/// The language reference.
#[no_mangle]
pub extern "C" fn ck_spec() -> *mut u8 {
    block(0, lang::spec::SPEC.as_bytes())
}

#[no_mangle]
pub extern "C" fn ck_version() -> *mut u8 {
    block(0, env!("CARGO_PKG_VERSION").as_bytes())
}

/// Handle one MCP JSON-RPC message. Returns the response line (empty for a
/// notification). Files the tools want to write are queued: fetch them with
/// `ck_mcp_writes` after each call.
///
/// # Safety
/// `msg` must be valid for `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn ck_mcp(msg: *const u8, len: usize) -> *mut u8 {
    WRITES.with(|w| w.borrow_mut().clear());
    let r = claykit::mcp::handle(text(msg, len), &Registered).unwrap_or_default();
    block(0, r.as_bytes())
}

/// The files queued by the last `ck_mcp` call, as a sequence of
/// `[name len u32][name][data len u32][data]` records; clears the queue.
#[no_mangle]
pub extern "C" fn ck_mcp_writes() -> *mut u8 {
    let mut out = Vec::new();
    WRITES.with(|w| {
        for (n, d) in w.borrow_mut().drain(..) {
            out.extend_from_slice(&(n.len() as u32).to_le_bytes());
            out.extend_from_slice(n.as_bytes());
            out.extend_from_slice(&(d.len() as u32).to_le_bytes());
            out.extend_from_slice(&d);
        }
    });
    block(0, &out)
}
