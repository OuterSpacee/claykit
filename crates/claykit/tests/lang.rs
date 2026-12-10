//! Script-language tests: evaluation, errors, asserts, JSON graph.

use claykit::lang::{run, run_json, Model, NoHost};

fn ok(src: &str) -> Model {
    match run(src, &NoHost).result {
        Ok(m) => m,
        Err(e) => panic!("script failed:\n{}\n--- script ---\n{}", e.render(src), src),
    }
}

fn err(src: &str) -> String {
    match run(src, &NoHost).result {
        Ok(_) => panic!("script should fail:\n{}", src),
        Err(e) => e.render(src),
    }
}

fn solid(m: &Model, name: &str) -> claykit::mesh::Mesh {
    let p = m.parts.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no part {}", name));
    let r = p.mesh.report();
    assert!(r.is_solid(), "part {} is not solid: {}", name, r.problems());
    p.mesh.clone()
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-9)
}

#[test]
fn basics_and_math() {
    let m = ok("let a = 2 + 3 * 4\nlet b = [for i in 0..4: i * i]\nprint a, sum(b), sin(30), 2^10, 7 % 4\nlet c = if a > 10 then \"big\" else \"small\"\nprint c, count(b), b[2]\n");
    assert_eq!(m.prints, vec!["14 14 0.5 1024 3", "big 4 4"]);
}

#[test]
fn units_and_suffixes() {
    let m = ok("units cm\npart b = box(10mm, 2, 1in)\nprint b.size\n");
    assert_eq!(m.prints, vec!["[1, 2, 2.54]"]);
    assert_eq!(m.unit, claykit::lang::Unit::Cm);
}

#[test]
fn plate_with_holes_volume() {
    let m = ok("set seg = 32\nlet hole = cyl(3, 20).move(z=-5)\npart plate = box(80, 60, 6) - hole.at([[-30,-20,0],[30,-20,0],[-30,20,0],[30,20,0]])\nassert plate.volume < 80*60*6\n");
    let mesh = solid(&m, "plate");
    let hole_area = claykit::poly2d::signed_area(&claykit::poly2d::circle(3.0, 32));
    let want = 80.0 * 60.0 * 6.0 - 4.0 * hole_area * 6.0;
    assert!(close(mesh.volume(), want, 1e-6), "{} vs {}", mesh.volume(), want);
}

#[test]
fn patterns() {
    let m = ok("part r = cube(2).linear(5, x=4)\npart q = cyl(1, 2).move(x=10).radial(6)\npart g = cube(1).grid(3, 2, 2)\n");
    assert!(close(solid(&m, "r").volume(), 40.0, 1e-9));
    assert_eq!(solid(&m, "q").report().components, 6);
    assert!(close(solid(&m, "g").volume(), 6.0, 1e-9));
}

#[test]
fn intersection_and_union() {
    let m = ok("part u = cube(10) + cube(10).move(x=5)\npart i = cube(10) & cube(10).move(x=5)\n");
    assert!(close(solid(&m, "u").volume(), 1500.0, 1e-9));
    assert!(close(solid(&m, "i").volume(), 500.0, 1e-9));
}

#[test]
fn user_functions() {
    let m = ok("fn peg(r, h=10) = cyl(r, h, seg=16)\npart a = peg(2)\npart b = peg(h=4, r=1)\nfn sq(x) = x * x\nprint sq(7)\n");
    assert_eq!(m.prints, vec!["49"]);
    assert!(solid(&m, "a").bbox().size()[2] == 10.0);
}

#[test]
fn asserts_report_values_and_lines() {
    let e = err("part b = box(10, 10, 10)\nassert b.volume > 2000, \"too small\"\n");
    assert!(e.contains("line 2"), "{}", e);
    assert!(e.contains("too small"), "{}", e);
    assert!(e.contains("1000") && e.contains("2000"), "{}", e);
    // Passing asserts are recorded.
    let m = ok("part b = cube(2)\nassert b.volume == 8\nassert b.closed\n");
    assert_eq!(m.asserts.len(), 2);
    assert!(m.asserts.iter().all(|a| a.passed));
}

#[test]
fn errors_have_position_and_hint() {
    let e = err("part a = cub(3)\n");
    assert!(e.contains("line 1, col 10"), "{}", e);
    assert!(e.contains("did you mean `cube`"), "{}", e);
    let e = err("part a = cube(3).mvoe(x=1)\n");
    assert!(e.contains("did you mean `.move`"), "{}", e);
    let e = err("let x = 3\npart a = cube(x) +\n");
    assert!(e.contains("line"), "{}", e);
    let e = err("part a = cube(3, foo=2)\n");
    assert!(e.contains("foo"), "{}", e);
}

#[test]
fn failure_names_parts() {
    // Torus tube radius larger than R fails with the function named.
    let e = err("part t = torus(2, 3)\n");
    assert!(e.contains("torus"), "{}", e);
}

#[test]
fn transactional() {
    let r = run("part a = cube(2)\nprint \"hello\"\npart b = cube(-1)\n", &NoHost);
    assert!(r.result.is_err());
    assert_eq!(r.prints, vec!["hello"]);
}

#[test]
fn profiles_extrude_revolve() {
    let m = ok("set seg = 64\npart washer = extrude(circle(10) - circle(4), 2)\npart cup = revolve(polygon([[0,0],[10,0],[10,20],[9,20],[9,1],[0,1]]))\n");
    let w = solid(&m, "washer");
    assert_eq!(w.report().genus(), 1);
    solid(&m, "cup");
}

#[test]
fn chamfer_and_fillet_box() {
    let m =
        ok("part a = box(20, 20, 10).chamfer(1, edges=\"top\")\npart b = box(20, 20, 10).fillet(2, edges=\"vertical\")\npart c = box(20, 20, 10).fillet(1)\n");
    let a = solid(&m, "a");
    // Four chamfered top edges remove 4 prisms of 0.5*1*1*20 minus corner overlaps.
    assert!(a.volume() < 4000.0 && a.volume() > 4000.0 - 4.0 * 0.5 * 20.0 - 1.0);
    let b = solid(&m, "b");
    let corner = 4.0 * (1.0 - std::f64::consts::PI / 4.0) * 4.0 * 10.0;
    assert!(close(b.volume(), 4000.0 - corner, 0.01), "{} vs {}", b.volume(), 4000.0 - corner);
    solid(&m, "c");
}

#[test]
fn shell_open_top() {
    let m = ok("part s = box(40, 30, 20).shell(2, open=\"top\")\n");
    let s = solid(&m, "s");
    let want = 40.0 * 30.0 * 20.0 - 36.0 * 26.0 * 18.0;
    assert!(close(s.volume(), want, 0.03), "{} vs {}", s.volume(), want);
}

#[test]
fn organic_blend() {
    let m = ok("set res = 0.5\npart blob = blend([ball(5), ball(4).move(x=6)], k=2)\n");
    let b = solid(&m, "blob");
    assert_eq!(b.report().components, 1);
}

#[test]
fn queries() {
    let m = ok("let a = cube(10)\nlet b = cube(10).move(x=15)\nprint clearance(a, b), overlap(a, cube(10).move(x=5))\nlet s = section(cyl(5, 10, seg=64), z=5)\nprint round(s.area), s.loops\n");
    assert_eq!(m.prints[0], "5 500");
    assert_eq!(m.prints[1], "78 1");
}

#[test]
fn sweep_and_loft() {
    let m = ok("part pipe = sweep(circle(1, seg=16), [[0,0,0],[0,0,10],[10,0,10],[10,0,20]])\npart vase = loft([circle(10), rect(12, 12), circle(6)], z=[0, 10, 30])\n");
    solid(&m, "pipe");
    solid(&m, "vase");
}

#[test]
fn json_graph_matches_script() {
    let j = r#"{"units": "mm", "set": {"seg": 32},
      "nodes": [
        {"let": "hole", "op": "cyl", "kw": {"r": 3, "h": 20}, "then": [{"op": "move", "kw": {"z": -5}}]},
        {"part": "plate", "expr": "box(80, 60, 6) - hole.at([[-30,-20,0],[30,20,0]])"},
        {"assert": "plate.volume > 20000", "msg": "too light"}]}"#;
    let a = match run_json(j, &NoHost).result {
        Ok(m) => m,
        Err(e) => panic!("{}", e.render(j)),
    };
    let b = ok("set seg = 32\nlet hole = cyl(r=3, h=20).move(z=-5)\npart plate = box(80, 60, 6) - hole.at([[-30,-20,0],[30,20,0]])\n");
    assert_eq!(a.parts[0].mesh.volume(), b.parts[0].mesh.volume());
    let bad = r#"{"nodes": [{"part": "p", "op": "cube", "args": [2]}, {"assert": "p.volume > 100"}]}"#;
    let e = run_json(bad, &NoHost).result.unwrap_err();
    assert!(e.json && e.line == 2, "{:?}", e);
}

#[test]
fn deterministic() {
    let src = "set res = 0.6\npart a = blend([ball(4), capsule([0,0,0],[8,0,0],2)], k=1.5)\npart b = box(10,10,10).fillet(1, edges=\"top\") - cyl(2, 30).move(z=-5)\n";
    let x = ok(src);
    let y = ok(src);
    for (p, q) in x.parts.iter().zip(&y.parts) {
        assert_eq!(p.mesh.pos, q.mesh.pos);
        assert_eq!(p.mesh.tri, q.mesh.tri);
    }
}

#[test]
fn bare_method_on_part_is_an_error() {
    // `name.method(...)` on its own line must not silently add a part.
    for (line, method) in [("mount.color(\"#4a90d9\")", "color"), ("mount.move(70, 0, 0)", "move"), ("mount.move(0, 0, -4).color(\"red\")", "move")] {
        let src = format!("part mount = box(20, 20, 5)\n{}\n", line);
        let e = err(&src);
        assert!(e.contains("line 2") && e.contains(&format!("`mount.{}(...)` on its own line does not change `mount`", method)), "{}", e);
        assert!(e.contains(&format!("mount = {}", line)) && e.contains("part mount = ..."), "{}", e);
        let l = claykit::lang::lint::lint(&src);
        assert_eq!(l.len(), 1, "{:?}", l.iter().map(|x| &x.msg).collect::<Vec<_>>());
        assert_eq!(l[0].line, 2);
    }
    // The two correct forms give exactly one part.
    let m = ok("part mount = box(20, 20, 5)\nmount = mount.move(70, 0, 0).color(\"#4a90d9\")\n");
    assert_eq!(m.parts.len(), 1);
    assert_eq!(m.parts[0].mesh.bbox().min[0], 60.0);
    let m = ok("part mount = box(20, 20, 5).move(70, 0, 0).color(\"#4a90d9\")\n");
    assert_eq!(m.parts.len(), 1);
}

#[test]
fn unnamed_shapes_are_errors_numbers_are_printed() {
    let e = err("part a = cube(5)\ncube(3).move(9)\n");
    assert!(e.contains("line 2") && e.contains("not an output") && e.contains("part name = ..."), "{}", e);
    let e = err("part a = cube(5)\na\n");
    assert!(e.contains("not an output"), "{}", e);
    assert!(!claykit::lang::lint::lint("part a = cube(5)\ncube(3) + cube(1)\n").is_empty());
    let m = ok("let x = 3\nx * 2\npart a = cube(x)\n");
    assert_eq!(m.prints, vec!["x * 2 = 6"]);
    assert_eq!(m.parts.len(), 1);
    // JSON graph nodes without a name are not outputs either.
    let r = run_json(r#"{"nodes": [{"part": "a", "op": "cube", "args": [5]}, {"op": "cube", "args": [3]}]}"#, &NoHost);
    assert!(r.result.is_err());
}

#[test]
fn assembly_overlaps_nesting_duplicates() {
    let src = "part a = box(20, 20, 10)\npart b = cyl(5, 30).move(5, 0, 0)\npart c = cube(4).move(-6, -6, 2)\npart d = box(20, 20, 10)\n";
    let m = ok(src);
    let msgs: Vec<&str> = m.assembly.iter().map(|x| x.1.as_str()).collect();
    assert!(msgs.iter().any(|s| s.contains("`a` and `b` overlap by")), "{:?}", msgs);
    assert!(msgs.iter().any(|s| s.contains("part `c` is entirely inside part `a`")), "{:?}", msgs);
    assert!(msgs.iter().any(|s| s.contains("`a` and `d` are the same solid")), "{:?}", msgs);
    assert_eq!(m.assembly[0].0, 2, "reported on the line of the later part");
    // Overlap volume: the part of the cylinder inside the box.
    let ov: f64 = m.assembly[0].1.split("overlap by ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    let cyl = solid(&m, "b").volume();
    assert!(close(ov, cyl / 3.0, 1e-3), "{} vs {}", ov, cyl / 3.0);
    let l = claykit::api::lint(src, &NoHost);
    assert_eq!(l.len(), m.assembly.len());
    // Touching parts (shared faces, also rotated ones) and separate parts are fine.
    let clean = "part a = box(20, 20, 10)\npart e = box(10, 10, 10).move(15, 0, 0)\npart f = box(10, 10, 10).rotate(z=30).move(0, 0, 10)\npart g = sphere(3).move(40, 0, 0)\n";
    assert!(ok(clean).assembly.is_empty());
    assert!(claykit::api::lint(clean, &NoHost).is_empty());
}

#[test]
fn lint_reports_evaluation_errors() {
    let l = claykit::api::lint("part a = cube(10)\npart b = a.fillet(20)\n", &NoHost);
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].line, 2);
    assert!(l[0].msg.contains("fillet"), "{}", l[0].msg);
}

#[test]
fn consecutive_cuts_are_batched() {
    // 30 holes cut one statement at a time: same solid as one batched cut.
    let mut seq = String::from("set seg = 32\nlet n = 30\nfn spot(i) = [cos(i * 12) * 30, sin(i * 12) * 30, 0]\nlet plate = cyl(40, 4)\n");
    for i in 0..30 {
        seq += &format!("plate = plate - cyl(2, 20).move(z=-5).move(spot({}))\n", i);
    }
    seq += "part p = plate\n";
    let batched = "set seg = 32\nlet n = 30\nfn spot(i) = [cos(i * 12) * 30, sin(i * 12) * 30, 0]\npart p = cyl(40, 4) - cyl(2, 20).move(z=-5).at([for i in 0..30: spot(i)])\n";
    let (a, b) = (solid(&ok(&seq), "p"), solid(&ok(batched), "p"));
    assert_eq!(a.report().genus(), 30);
    assert!(close(a.volume(), b.volume(), 1e-9), "{} vs {}", a.volume(), b.volume());
    // A cut that uses the solid itself is not batched (it needs the current value).
    let m = ok("part p = box(20, 20, 10)\np = p - p.move(15, 0, 0)\np = p - p.move(0, 15, 0)\n");
    assert!(close(solid(&m, "p").volume(), 15.0 * 15.0 * 10.0, 1e-9));
    // Errors inside a run still point at their own line.
    let e = err("part p = box(20, 20, 10)\np = p - cyl(2, 30)\np = p - 5\np = p - cyl(2, 30).move(5)\n");
    assert!(e.contains("line 3"), "{}", e);
}

#[test]
fn step_flat_faces_are_single_faces_with_holes() {
    // A plate with two through holes: 6 flat faces (top and bottom with two
    // inner loops each) plus one face per facet of the hole walls.
    let m = ok("part p = box(40, 20, 5) - cyl(3, 20, seg=16).move(z=-5).at([[-10, 0, 0], [10, 0, 0]])\n");
    let s = claykit::io::step(&m);
    let faces = s.matches("ADVANCED_FACE(").count();
    assert_eq!(faces, 6 + 2 * 16, "{}", faces);
    assert_eq!(s.matches("FACE_OUTER_BOUND(").count(), faces);
    assert_eq!(s.matches("=FACE_BOUND(").count(), 4, "inner loops");
    assert_eq!(s.matches("PLANE(").count(), faces);
    assert_eq!(s, claykit::io::step(&ok("part p = box(40, 20, 5) - cyl(3, 20, seg=16).move(z=-5).at([[-10, 0, 0], [10, 0, 0]])\n")));
}

#[test]
fn organic_meshes_are_simplified_within_a_bound() {
    let src = "part b = blend([sphere(10), sphere(7).move(12, 0, 0), capsule([0, 0, 0], [0, 0, 20], 4)], 4)\n";
    let on = solid(&ok(src), "b");
    let off = solid(&ok(&format!("set simplify = false\n{}", src)), "b");
    assert!(on.tri.len() * 2 < off.tri.len(), "{} vs {}", on.tri.len(), off.tri.len());
    assert_eq!(on.report().genus(), 0);
    assert!(close(on.volume(), off.volume(), 5e-3), "{} vs {}", on.volume(), off.volume());
    // Every simplified vertex stays close to the full-resolution surface.
    let d = claykit::sdf::MeshDist::new(&off);
    let res = off.bbox().diag() / 100.0;
    let worst = on.pos.iter().step_by(5).map(|p| d.signed_distance(*p).abs()).fold(0.0, f64::max);
    assert!(worst < res, "worst {} res {}", worst, res);
    assert!(claykit::selfx::self_intersections(&on, 1) == 0);
    assert!(err("set simplify = 3\n").contains("true or false"));
}

#[test]
fn text_solids_engrave_and_emboss() {
    let m = ok("part o = text(\"O\", size=10, h=2)\npart b = text(\"B8\", size=10, h=2).move(x=30)\npart plate = (box(60, 20, 4) - text(\"claykit\", size=8, h=2).move(z=3)).move(y=40)\n");
    assert_eq!(solid(&m, "o").report().genus(), 1);
    assert_eq!(solid(&m, "b").report().genus(), 4);
    // Capital letters are `size` tall plus the stroke width; text stands on z = 0.
    let bb = solid(&m, "b").bbox();
    assert!(close(bb.size()[1], 10.0 * 1.12, 0.02), "{:?}", bb.size());
    assert!(bb.min[2].abs() < 1e-9 && close(bb.max[2], 2.0, 1e-9));
    // Engraving removes material without going through.
    let plate = solid(&m, "plate");
    assert_eq!(plate.report().genus(), 0);
    assert!(plate.volume() < 60.0 * 20.0 * 4.0 - 20.0);
    assert!(err("part t = text(\"caf\u{e9}\")\n").contains("not in the font"));
    let a = claykit::io::step(&ok("part t = text(\"Ag\", size=6)\n"));
    assert_eq!(a, claykit::io::step(&ok("part t = text(\"Ag\", size=6)\n")));
}

#[test]
fn loft_keeps_the_corners_of_its_profiles() {
    let m = ok("part r2 = loft([rect(10, 30), rect(10, 30)], z=[0, 10])\nprint r2.volume, section(r2, z=5).area\npart tw = loft([rect(20, 20), rect(10, 30)], z=[0, 10]).move(x=40)\nprint section(tw, z=0.01).area, section(tw, z=9.99).area\n");
    assert_eq!(m.prints[0], "3000 300");
    assert!(close(solid(&m, "tw").volume(), 11000.0 / 3.0, 1e-9));
    let s: Vec<f64> = m.prints[1].split(' ').map(|x| x.parse().unwrap()).collect();
    assert!(close(s[0], 400.0, 1e-3) && close(s[1], 300.0, 1e-3), "{:?}", s);
}

#[test]
fn loft_cuts_the_holes_of_its_profiles() {
    let m = ok("part a = loft([rect(20, 20) - rect(10, 10), rect(20, 20) - rect(10, 10)], z=[0, 10])\npart b = loft([circle(10) - circle(4), rect(16, 16) - rect(6, 6)], z=[0, 10]).move(x=40)\n");
    let a = solid(&m, "a");
    assert!(close(a.volume(), 3000.0, 1e-9), "{}", a.volume());
    assert_eq!(a.report().genus(), 1);
    assert_eq!(solid(&m, "b").report().genus(), 1);
    let e = err("part a = loft([circle(10) - circle(5), rect(16, 16)], z=[0, 10])\n");
    assert!(e.contains("line 1, col 15") && e.contains("same number of holes") && e.contains("hint:"), "{}", e);
}

#[test]
fn roundings_that_do_not_fit_are_argument_errors() {
    // Used to give an empty part without a word.
    let e = err("part b = box(10,10,10).fillet(50, edges=\"vertical\")\n");
    assert!(e.contains("error (line 1, col 31): fillet(): radius 50 is too large for `<box at line 1>`"), "{}", e);
    assert!(e.contains("|                               ^^\n"), "{}", e);
    assert!(e.contains("hint: use a radius smaller than 5, or select fewer edges"), "{}", e);
    let e = err("part b = box(10,10,10).chamfer(50, edges=\"vertical\")\n");
    assert!(e.contains("chamfer(): size 50 is too large") && e.contains("smaller than 5"), "{}", e);
    // Used to round the box into a smaller, wrong shape.
    let e = err("part b = box(10,10,10).chamfer(6, edges=\"vertical\")\n");
    assert!(e.contains("too large") && e.contains("smaller than 5"), "{}", e);
    let e = err("part b = box(40,40,2).fillet(5, edges=\"top\")\n");
    assert!(e.contains("too large") && e.contains("smaller than 2"), "{}", e);
    // Used to return the box unchanged.
    let e = err("part b = box(10,10,10).fillet(1e-5, edges=\"vertical\")\n");
    assert!(e.contains("too small") && e.contains("hint:"), "{}", e);
    // Sizes that fit still work.
    let m = ok("part b = box(10,10,10).fillet(4.9, edges=\"vertical\")\n");
    assert!(solid(&m, "b").volume() < 1000.0);
}

#[test]
fn offsets_and_shells_that_remove_everything_are_errors() {
    // Used to give an empty part without a word.
    let e = err("part a = box(10,10,10).offset(-6)\n");
    assert!(e.contains("error (line 1, col 24): offset(-6) removes the whole shape") && e.contains("hint: use an offset above -5"), "{}", e);
    let e = err("part a = ball(5).offset(-6).move(x=3)\n");
    assert!(e.contains("offset(-6) removes the whole shape") && e.contains("hint:"), "{}", e);
    assert!(solid(&ok("part a = box(10,10,10).offset(-4)\n"), "a").volume() > 0.0);
    // Shells thicker than the part were already errors; keep them so.
    for s in ["box(10,10,10).shell(6)", "box(10,10,10).shell(5, open=\"top\")", "sphere(5).shell(5)"] {
        let e = err(&format!("part a = {}\n", s));
        assert!(e.contains("thicker than the part"), "{}", e);
    }
}
