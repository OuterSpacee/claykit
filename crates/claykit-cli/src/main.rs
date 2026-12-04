//! claykit command-line interface.

mod mcp;

use claykit::api::{self, ImageOpts};
use claykit::json::Json;
use claykit::lang::{self, Host, Model};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "claykit - headless 3D modeling for scripts and agents

usage: claykit <command> [options]

commands:
  run <model> [-o out.ext]...   evaluate a .clay script or .json graph and write
                                outputs: .stl .obj .glb .3mf .step .png .svg
  check <model>                 evaluate and report parts, asserts and problems
  lint <model>                  static checks, then evaluation errors and
                                overlapping parts; prints nothing when clean
  render <model> -o out.png     preview image (--view iso|front|back|left|right|top|bottom|4)
  turntable <model> -o dir      numbered PNG frames plus an animated PNG
  drawing <model> -o out.svg    dimensioned front/top/right drawing
  convert <mesh> -o out.ext     convert or repair a mesh (.stl .obj .glb in)
  info <mesh>                   report on a mesh file
  to-json <model.clay>          print the model as a JSON operation graph
  spec                          print the language reference
  mcp                           run the MCP server on stdin/stdout

options:
  -o, --out PATH      output file (repeatable)
  --part NAME         only output this part (repeatable)
  --json              machine-readable output
  --sandbox           forbid reading files from the script (import)
  --view NAME         view for PNG output (default iso)
  --size WxH          image size (default 800x600)
  --no-edges          no outlines in renders
  --frames N          turntable frames (default 24)
  --elevation DEG     turntable camera elevation (default 25)
  --delay MS          turntable frame time (default 80)
  --repair            repair meshes in convert
  -V, --version       print the version
Use `-` as the model path to read from stdin.";

struct Args {
    cmd: String,
    input: Option<String>,
    outs: Vec<String>,
    parts: Vec<String>,
    json: bool,
    sandbox: bool,
    img: ImageOpts,
    frames: usize,
    elevation: f64,
    delay: u16,
    repair: bool,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        cmd: String::new(),
        input: None,
        outs: Vec::new(),
        parts: Vec::new(),
        json: false,
        sandbox: false,
        img: ImageOpts::default(),
        frames: 24,
        elevation: 25.0,
        delay: 80,
        repair: false,
    };
    let mut i = 0;
    let need = |i: usize, flag: &str| -> Result<String, String> { argv.get(i + 1).cloned().ok_or_else(|| format!("{} needs a value", flag)) };
    while i < argv.len() {
        let s = argv[i].as_str();
        match s {
            "-o" | "--out" => {
                a.outs.push(need(i, s)?);
                i += 1;
            }
            "--part" => {
                a.parts.push(need(i, s)?);
                i += 1;
            }
            "--json" => a.json = true,
            "--sandbox" => a.sandbox = true,
            "--no-edges" => a.img.edges = false,
            "--repair" => a.repair = true,
            "--view" => {
                a.img.view = need(i, s)?;
                i += 1;
            }
            "--size" => {
                let v = need(i, s)?;
                let (w, h) = v.split_once(['x', 'X']).ok_or("--size must look like 800x600")?;
                a.img.w = w.parse().map_err(|_| "--size must look like 800x600")?;
                a.img.h = h.parse().map_err(|_| "--size must look like 800x600")?;
                i += 1;
            }
            "--frames" => {
                a.frames = need(i, s)?.parse().map_err(|_| "--frames needs a number")?;
                if a.frames == 0 || a.frames > 720 {
                    return Err("--frames must be from 1 to 720".into());
                }
                i += 1;
            }
            "--elevation" => {
                a.elevation = need(i, s)?.parse().map_err(|_| "--elevation needs a number")?;
                i += 1;
            }
            "--delay" => {
                a.delay = need(i, s)?.parse().map_err(|_| "--delay needs a number of milliseconds")?;
                i += 1;
            }
            "-h" | "--help" | "-V" | "--version" if a.cmd.is_empty() => a.cmd = s.to_string(),
            _ if s.starts_with('-') && s != "-" => return Err(format!("unknown option `{}` (see `claykit help`)", s)),
            _ => {
                if a.cmd.is_empty() {
                    a.cmd = s.to_string();
                } else if a.input.is_none() {
                    a.input = Some(s.to_string());
                } else {
                    return Err(format!("unexpected argument `{}`", s));
                }
            }
        }
        i += 1;
    }
    Ok(a)
}

/// Reads files for `import()` relative to the script's folder.
struct FsHost {
    base: PathBuf,
    sandbox: bool,
}

impl Host for FsHost {
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String> {
        if self.sandbox {
            return Err("file access is disabled (--sandbox)".into());
        }
        let p = Path::new(path);
        let full = if p.is_absolute() { p.to_path_buf() } else { self.base.join(p) };
        std::fs::read(&full).map_err(|e| format!("cannot read {}: {}", full.display(), e))
    }
}

fn read_input(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| format!("cannot read stdin: {}", e))?;
        return Ok(s);
    }
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {}", path, e))
}

/// Write all files or none: each goes to a temporary name first.
fn write_all(files: &[(String, Vec<u8>)]) -> Result<(), String> {
    let mut temps = Vec::new();
    for (path, data) in files {
        let p = Path::new(path);
        if let Some(dir) = p.parent() {
            if !dir.as_os_str().is_empty() && !dir.exists() {
                std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
            }
        }
        let tmp = format!("{}.claykit-tmp", path);
        if let Err(e) = std::fs::write(&tmp, data) {
            for t in &temps {
                let _ = std::fs::remove_file(t);
            }
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("cannot write {}: {}", path, e));
        }
        temps.push(tmp);
    }
    for (t, (path, _)) in temps.iter().zip(files) {
        std::fs::rename(t, path).map_err(|e| format!("cannot write {}: {}", path, e))?;
    }
    Ok(())
}

struct Fail {
    text: String,
    json: Json,
}

fn fail(msg: impl Into<String>) -> Fail {
    let msg = msg.into();
    Fail { text: format!("error: {}\n", msg), json: Json::obj().with("ok", false).with("error", Json::obj().with("message", msg.as_str())) }
}

fn title_of(input: &str) -> String {
    let name = input.rsplit(['/', '\\']).next().unwrap_or(input);
    name.rsplit_once('.').map(|x| x.0).unwrap_or(name).to_string()
}

fn host_for(a: &Args, input: &str) -> FsHost {
    let base = if input == "-" { std::env::current_dir().unwrap_or_default() } else { Path::new(input).parent().map(|p| p.to_path_buf()).unwrap_or_default() };
    FsHost { base, sandbox: a.sandbox }
}

fn evaluate(a: &Args) -> Result<(String, Model, Vec<String>), Fail> {
    let input = a.input.as_deref().ok_or_else(|| fail(format!("`{}` needs a model file (or - for stdin)", a.cmd)))?;
    let src = read_input(input).map_err(fail)?;
    let host = host_for(a, input);
    let run = api::evaluate(&src, &host);
    match run.result {
        Ok(m) => Ok((src, m, run.prints)),
        Err(e) => {
            let mut text = String::new();
            for p in &run.prints {
                text += p;
                text += "\n";
            }
            text += &e.render(&src);
            Err(Fail { text, json: Json::obj().with("ok", false).with("error", e.to_json()).with("prints", run.prints) })
        }
    }
}

fn cmd_run(a: &Args) -> Result<(String, Json), Fail> {
    let (_, model, prints) = evaluate(a)?;
    let model = api::select(&model, &a.parts).map_err(fail)?;
    let title = title_of(a.input.as_deref().unwrap_or("model"));
    let mut files = Vec::new();
    for o in &a.outs {
        let ext = api::ext_of(o);
        let bytes = api::output(&model, &ext, &a.img, &title).map_err(|e| fail(format!("{}: {}", o, e)))?;
        files.push((o.clone(), bytes));
    }
    write_all(&files).map_err(fail)?;
    let mut text = String::new();
    for p in &prints {
        text += p;
        text += "\n";
    }
    text += &api::model_text(&model);
    for (o, b) in &files {
        text += &format!("wrote {} ({} bytes)\n", o, b.len());
    }
    let mut j = api::model_json(&model);
    if !files.is_empty() {
        j.push("outputs", files.iter().map(|f| f.0.clone()).collect::<Vec<String>>());
    }
    Ok((text, j))
}

fn cmd_check(a: &Args) -> Result<(String, Json), Fail> {
    let (_, model, prints) = evaluate(a)?;
    let bad: Vec<String> = model.parts.iter().filter(|p| !p.mesh.is_empty() && !p.mesh.report().is_solid()).map(|p| p.name.clone()).collect();
    let mut text = String::new();
    for p in &prints {
        text += p;
        text += "\n";
    }
    text += &api::model_text(&model);
    if model.parts.is_empty() {
        text += "note: the model has no parts\n";
    }
    if !bad.is_empty() {
        return Err(Fail { text: text + &format!("error: not closed: {}\n", bad.join(", ")), json: api::model_json(&model).with("ok", false) });
    }
    Ok((text, api::model_json(&model)))
}

fn cmd_lint(a: &Args) -> Result<(String, Json), Fail> {
    let input = a.input.as_deref().ok_or_else(|| fail("`lint` needs a model file"))?;
    let src = read_input(input).map_err(fail)?;
    let found = api::lint(&src, &host_for(a, input));
    let j = api::lint_json(&found);
    if found.is_empty() {
        return Ok((String::new(), j));
    }
    let text: String = found.iter().map(|l| l.render() + "\n").collect();
    Err(Fail { text, json: j })
}

fn out_one(a: &Args, ext: &str) -> Result<String, Fail> {
    match a.outs.as_slice() {
        [o] => Ok(o.clone()),
        [] if !ext.is_empty() => Ok(format!("{}.{}", title_of(a.input.as_deref().unwrap_or("model")), ext)),
        _ => Err(fail(format!("`{}` takes one -o output", a.cmd))),
    }
}

fn cmd_render(a: &Args) -> Result<(String, Json), Fail> {
    let (_, model, _) = evaluate(a)?;
    let model = api::select(&model, &a.parts).map_err(fail)?;
    let out = out_one(a, "png")?;
    if api::ext_of(&out) != "png" {
        return Err(fail("render writes .png files"));
    }
    let bytes = api::output(&model, "png", &a.img, "").map_err(fail)?;
    write_all(&[(out.clone(), bytes)]).map_err(fail)?;
    Ok((format!("wrote {}\n", out), Json::obj().with("ok", true).with("outputs", vec![out])))
}

fn cmd_drawing(a: &Args) -> Result<(String, Json), Fail> {
    let (_, model, _) = evaluate(a)?;
    let model = api::select(&model, &a.parts).map_err(fail)?;
    let out = out_one(a, "svg")?;
    let title = title_of(a.input.as_deref().unwrap_or("model"));
    let bytes = api::output(&model, "svg", &a.img, &title).map_err(fail)?;
    write_all(&[(out.clone(), bytes)]).map_err(fail)?;
    Ok((format!("wrote {}\n", out), Json::obj().with("ok", true).with("outputs", vec![out])))
}

fn cmd_turntable(a: &Args) -> Result<(String, Json), Fail> {
    let (_, model, _) = evaluate(a)?;
    let model = api::select(&model, &a.parts).map_err(fail)?;
    if model.parts.is_empty() {
        return Err(fail("the model has no parts"));
    }
    let dir = out_one(a, "")?;
    let (w, h) = if a.img.w == 800 && a.img.h == 600 { (480, 360) } else { (a.img.w, a.img.h) };
    let frames = claykit::render::turntable(&api::items(&model), a.frames, w, h, a.elevation);
    let mut files = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        files.push((format!("{}/frame_{:03}.png", dir, i), claykit::render::png(f)));
    }
    files.push((format!("{}/turntable.png", dir), claykit::render::apng(&frames, a.delay)));
    write_all(&files).map_err(fail)?;
    let names: Vec<String> = files.iter().map(|f| f.0.clone()).collect();
    Ok((format!("wrote {} frames and {}/turntable.png (animated)\n", frames.len(), dir), Json::obj().with("ok", true).with("outputs", names)))
}

fn mesh_model(a: &Args) -> Result<Model, Fail> {
    let input = a.input.as_deref().ok_or_else(|| fail(format!("`{}` needs a mesh file", a.cmd)))?;
    let bytes = std::fs::read(input).map_err(|e| fail(format!("cannot read {}: {}", input, e)))?;
    let mut mesh = claykit::io::import_in(&bytes, &api::ext_of(input), 1.0).map_err(|e| fail(format!("{}: {}", input, e)))?;
    let mut warnings = Vec::new();
    if a.repair {
        let (m2, notes) = claykit::ops::repair(&mesh);
        mesh = m2;
        warnings = notes;
    }
    Ok(Model {
        unit: lang::Unit::Mm,
        parts: vec![lang::Part { name: title_of(input), mesh, color: [0.72, 0.74, 0.78] }],
        prints: Vec::new(),
        asserts: Vec::new(),
        warnings,
        assembly: Vec::new(),
    })
}

fn cmd_info(a: &Args) -> Result<(String, Json), Fail> {
    let model = mesh_model(a)?;
    Ok((api::model_text(&model), api::model_json(&model)))
}

fn cmd_convert(a: &Args) -> Result<(String, Json), Fail> {
    let model = mesh_model(a)?;
    if a.outs.is_empty() {
        return Err(fail("convert needs -o output"));
    }
    let mut files = Vec::new();
    for o in &a.outs {
        let bytes = api::output(&model, &api::ext_of(o), &a.img, &title_of(o)).map_err(|e| fail(format!("{}: {}", o, e)))?;
        files.push((o.clone(), bytes));
    }
    write_all(&files).map_err(fail)?;
    let mut text = api::model_text(&model);
    for (o, b) in &files {
        text += &format!("wrote {} ({} bytes)\n", o, b.len());
    }
    Ok((text, api::model_json(&model)))
}

fn cmd_to_json(a: &Args) -> Result<(String, Json), Fail> {
    let input = a.input.as_deref().ok_or_else(|| fail("`to-json` needs a .clay file"))?;
    let src = read_input(input).map_err(fail)?;
    let j = lang::graph::from_script(&src).map_err(|e| Fail { text: e.render(&src), json: Json::obj().with("ok", false).with("error", e.to_json()) })?;
    Ok((j.to_string() + "\n", j))
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let a = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {}", e);
            return ExitCode::from(2);
        }
    };
    let res = match a.cmd.as_str() {
        "" | "help" | "-h" | "--help" => {
            println!("{}", HELP);
            return ExitCode::SUCCESS;
        }
        "-V" | "--version" | "version" => {
            println!("claykit {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        "spec" => {
            print!("{}", lang::spec::SPEC);
            return ExitCode::SUCCESS;
        }
        "mcp" => {
            mcp::serve();
            return ExitCode::SUCCESS;
        }
        "run" => cmd_run(&a),
        "check" => cmd_check(&a),
        "lint" => cmd_lint(&a),
        "render" => cmd_render(&a),
        "turntable" => cmd_turntable(&a),
        "drawing" => cmd_drawing(&a),
        "convert" => cmd_convert(&a),
        "info" => cmd_info(&a),
        "to-json" => cmd_to_json(&a),
        other => Err(fail(format!("unknown command `{}` (see `claykit help`)", other))),
    };
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match res {
        Ok((text, j)) => {
            if a.json {
                let _ = writeln!(out, "{}", j);
            } else {
                let _ = write!(out, "{}", text);
            }
            ExitCode::SUCCESS
        }
        Err(f) => {
            if a.json {
                let _ = writeln!(out, "{}", f.json);
            } else {
                let _ = out.flush();
                eprint!("{}", f.text);
            }
            ExitCode::from(1)
        }
    }
}
