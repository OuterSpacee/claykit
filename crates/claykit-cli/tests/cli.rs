//! End-to-end tests of the command-line tool.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_claykit"))
}

/// A folder for one test, removed again when the test ends.
struct TempDir(PathBuf);

impl std::ops::Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(name: &str) -> TempDir {
    let d = std::env::temp_dir().join(format!("claykit-cli-test-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    TempDir(d)
}

fn run(args: &[&str]) -> Output {
    bin().args(args).output().unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn example(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name).to_string_lossy().into_owned()
}

fn write(dir: &Path, name: &str, s: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, s).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn run_writes_every_format_deterministically() {
    let d = tmp("formats");
    let model = example("disc.clay");
    let outs = ["a.stl", "a.obj", "a.glb", "a.3mf", "a.step", "a.png", "a.svg"];
    let mut args = vec!["run", model.as_str()];
    let paths: Vec<String> = outs.iter().map(|o| d.join(o).to_string_lossy().into_owned()).collect();
    for p in &paths {
        args.push("-o");
        args.push(p);
    }
    let o = run(&args);
    assert!(o.status.success(), "{}", text(&o));
    let first: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
    assert_eq!(&first[5][..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    assert!(String::from_utf8_lossy(&first[6]).contains("<svg"));
    let o = run(&args);
    assert!(o.status.success());
    for (p, a) in paths.iter().zip(&first) {
        assert_eq!(&std::fs::read(p).unwrap(), a, "{} differs between runs", p);
    }
}

#[test]
fn failure_writes_nothing_and_reports_position() {
    let d = tmp("fail");
    let src = write(&d, "bad.clay", "part a = cube(10)\npart b = cube(10).fillet(20)\n");
    let out = d.join("x.stl");
    let o = run(&["run", &src, "-o", out.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    let t = text(&o);
    assert!(t.contains("line 2") && t.contains("fillet"), "{}", t);
    assert!(!out.exists());
    // JSON errors carry the line and the part names.
    let o = run(&["run", &src, "--json"]);
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(s.contains("\"ok\":false") && s.contains("\"line\":2"), "{}", s);
}

#[test]
fn lint_is_silent_when_clean() {
    let d = tmp("lint");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "clay") {
            let o = run(&["lint", p.to_str().unwrap()]);
            assert!(o.status.success() && o.stdout.is_empty() && o.stderr.is_empty(), "{}: {}", p.display(), text(&o));
        }
    }
    let bad = write(&d, "bad.clay", "let unused = 3\npart a = cub(2)\n");
    let o = run(&["lint", &bad]);
    assert_eq!(o.status.code(), Some(1));
    let t = text(&o);
    assert!(t.contains("unused") && t.contains("cube"), "{}", t);
}

#[test]
fn turntable_frames_and_animation() {
    let d = tmp("turn");
    let dir = d.join("frames");
    let o = run(&["turntable", &example("pipe.clay"), "-o", dir.to_str().unwrap(), "--frames", "8", "--size", "160x120"]);
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..8 {
        assert!(dir.join(format!("frame_{:03}.png", i)).exists());
    }
    let anim = std::fs::read(dir.join("turntable.png")).unwrap();
    assert!(anim.windows(4).any(|w| w == b"acTL"));
    assert_eq!(anim.windows(4).filter(|w| w == b"fcTL").count(), 8);
}

#[test]
fn json_graph_and_to_json() {
    let d = tmp("json");
    let o = run(&["to-json", &example("disc.clay")]);
    assert!(o.status.success(), "{}", text(&o));
    let g = write(&d, "disc.json", &String::from_utf8_lossy(&o.stdout));
    let a = run(&["check", &example("disc.clay"), "--json"]);
    let b = run(&["check", &g, "--json"]);
    assert!(b.status.success(), "{}", text(&b));
    assert_eq!(a.stdout, b.stdout);
}

#[test]
fn sandbox_blocks_imports_and_convert_roundtrip() {
    let d = tmp("import");
    let stl = d.join("cube.stl");
    let src = write(&d, "cube.clay", "part c = cube(10)\n");
    assert!(run(&["run", &src, "-o", stl.to_str().unwrap()]).status.success());
    let user = write(&d, "use.clay", "part p = box(30, 30, 5) - import(\"cube.stl\").move(z=-2)\nassert p.volume == 30*30*5 - 10*10*5\n");
    let o = run(&["check", &user]);
    assert!(o.status.success(), "{}", text(&o));
    let o = run(&["check", &user, "--sandbox"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o).contains("disabled"));
    let glb = d.join("cube.glb");
    let o = run(&["convert", stl.to_str().unwrap(), "-o", glb.to_str().unwrap()]);
    assert!(o.status.success(), "{}", text(&o));
    let o = run(&["info", glb.to_str().unwrap()]);
    // GLB is stored in metres and read back in millimetres.
    assert!(text(&o).contains("closed") && text(&o).contains("size 10 x 10 x 10 mm"), "{}", text(&o));
}

#[test]
fn spec_and_help() {
    let o = run(&["spec"]);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("assert"));
    let o = run(&["--version"]);
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("claykit "));
    let o = run(&["frobnicate"]);
    assert_eq!(o.status.code(), Some(1));
}
