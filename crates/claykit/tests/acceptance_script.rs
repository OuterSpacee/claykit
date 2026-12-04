//! Script-level versions of the acceptance cases. Each one runs a claykit
//! script (most are the files in `examples/`) and checks the result.

use claykit::lang::{run, Host, Model, NoHost};
use claykit::math::{m, Rng};
use claykit::mesh::Mesh;
use std::time::Instant;

fn ok_with(src: &str, host: &dyn Host) -> Model {
    match run(src, host).result {
        Ok(m) => m,
        Err(e) => panic!("script failed:\n{}", e.render(src)),
    }
}

fn ok(src: &str) -> Model {
    ok_with(src, &NoHost)
}

fn part<'a>(m: &'a Model, name: &str) -> &'a Mesh {
    let p = &m.parts.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no part {}", name)).mesh;
    let r = p.report();
    assert!(r.is_solid(), "{}: {}", name, r.problems());
    p
}

fn ngon_area(r: f64, n: usize) -> f64 {
    0.5 * n as f64 * r * r * m::sin(2.0 * std::f64::consts::PI / n as f64)
}

// 1. Hollow sphere, two cuts, then a lamp shade with 280 holes.
#[test]
fn a1_hollow_sphere_and_lamp() {
    let m = ok("set seg = 96\nlet shell = sphere(150) - sphere(146)\n\
        part cut = shell - sphere(10.5).move([27.019099381420435, -140.73012566119922, 37.0]) - sphere(10.5).move([128.77727803391915, -64.51117005739926, 34.04])\n\
        assert cut.volume < shell.volume\n");
    part(&m, "cut");
    let t = Instant::now();
    let m = ok(include_str!("../../../examples/lamp.clay"));
    let el = t.elapsed();
    let lamp = part(&m, "lamp");
    assert_eq!(lamp.report().genus(), 279);
    eprintln!("lamp script: {:?}", el);
    assert!(el.as_secs_f64() < 60.0, "lamp took {:?}", el);
}

// 2. Lattice mast: beams joined one statement at a time.
fn mast_script(tiers: usize) -> String {
    let mut s = String::from("units m\nlet t = 0.6\nlet a = 5\nlet h = 8\nlet l = sqrt((2 * a) ^ 2 + h ^ 2)\nlet tilt = atan2(h, 2 * a)\n");
    s += &format!("let tiers = {}\n", tiers);
    s += "fn post(sx, sy) = box(t, t, tiers * h).move(sx * a, sy * a)\n";
    s += "fn brace(k, face, s) = box(l, t, t, center=true).rotate(y=s * tilt).move(0, a, k * h + h / 2).rotate(z=90 * face)\n";
    s += "fn ring(k, face) = box(2 * a, t, t, center=true).move(0, a, (k + 1) * h).rotate(z=90 * face)\n";
    s += "let mast = post(1, 1)\nmast = mast + post(1, -1)\nmast = mast + post(-1, -1)\nmast = mast + post(-1, 1)\n";
    for k in 0..tiers {
        for f in 0..4 {
            s += &format!("mast = mast + brace({k}, {f}, 1)\nmast = mast + brace({k}, {f}, -1)\nmast = mast + ring({k}, {f})\n");
        }
    }
    s += "part mast = mast\nassert mast.closed\n";
    s
}

#[test]
fn a2_lattice_mast_script() {
    let t = Instant::now();
    let m12 = ok(&mast_script(12));
    eprintln!("mast script, 148 sequential unions: {:?}", t.elapsed());
    let mast12 = part(&m12, "mast");
    assert_eq!(mast12.report().components, 1);
    let v: Vec<f64> = (1..=3).map(|n| part(&ok(&mast_script(n)), "mast").volume()).collect();
    let d1 = v[1] - v[0];
    let q = claykit::boolean::grid_quantum(&[mast12]);
    let tol = q * mast12.area() / 12.0;
    assert!(((v[2] - v[1]) - d1).abs() < tol, "{:?}", v);
    assert!(((mast12.volume() - v[0]) / 11.0 - d1).abs() < tol);
    // The batched example gives the same solid.
    let ex = ok(include_str!("../../../examples/mast.clay"));
    let vb = part(&ex, "mast").volume();
    assert!((vb - mast12.volume()).abs() < tol * 12.0, "{} vs {}", vb, mast12.volume());
}

// 3. Board with 24 blind holes drilled one at a time at random positions.
fn board_script(seed: u64, faces: u64) -> (String, Option<f64>) {
    let (x0, y0, z0) = (18.0, 0.0, 100.0);
    let (sx, sy, sz) = (564.0, 560.0, 18.0);
    let (rad, depth) = (4.0, 9.0);
    let mut r = Rng::new(seed);
    let mut s =
        format!("let board = box({sx}, {sy}, {sz}).move({}, {}, {z0})\nlet drill = cyl({rad}, {depth}, seg=25, center=true)\n", x0 + sx / 2.0, y0 + sy / 2.0);
    let mut boxes: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for _ in 0..24 {
        let face = r.below(faces);
        let quarter = 90 * r.below(4);
        let (x, y) = (r.range(x0 + 6.0, x0 + sx - 6.0), r.range(y0 + 6.0, y0 + sy - 6.0));
        let zc = r.range(z0 + 5.0, z0 + sz - 5.0);
        let (cut, lo, hi) = match face {
            0 => (format!("drill.rotate(z={quarter}).move({x:?}, {y:?}, {:?})", z0 + depth / 2.0), [x - rad, y - rad, z0], [x + rad, y + rad, z0 + depth]),
            1 => (
                format!("drill.rotate(z={quarter}).move({x:?}, {y:?}, {:?})", z0 + sz - depth / 2.0),
                [x - rad, y - rad, z0 + sz - depth],
                [x + rad, y + rad, z0 + sz],
            ),
            2 => (
                format!("drill.rotate(z={quarter}).rotate(x=-90).move({x:?}, {:?}, {zc:?})", y0 + depth / 2.0),
                [x - rad, y0, zc - rad],
                [x + rad, y0 + depth, zc + rad],
            ),
            _ => (
                format!("drill.rotate(z={quarter}).rotate(y=90).move({:?}, {y:?}, {zc:?})", x0 + depth / 2.0),
                [x0, y - rad, zc - rad],
                [x0 + depth, y + rad, zc + rad],
            ),
        };
        s += &format!("board = board - {}\nassert board.closed\n", cut);
        boxes.push((lo, hi));
    }
    s += "part board = board\n";
    let disjoint = boxes.iter().enumerate().all(|(i, a)| boxes[i + 1..].iter().all(|b| (0..3).any(|k| a.1[k] < b.0[k] || b.1[k] < a.0[k])));
    let exp = sx * sy * sz - 24.0 * ngon_area(rad, 25) * depth;
    (s, if disjoint { Some(exp) } else { None })
}

#[test]
fn a3_board_blind_holes_script() {
    let mut checked = 0;
    for (seeds, faces) in [(0..100u64, 1u64), (1000..1100, 4)] {
        for seed in seeds {
            let (src, exp) = board_script(seed, faces);
            let m = ok(&src);
            let b = part(&m, "board");
            if let Some(e) = exp {
                assert!((b.volume() - e).abs() < 1e-6 * e, "seed {}: {} vs {}", seed, b.volume(), e);
                checked += 1;
            }
        }
    }
    assert!(checked > 70, "{}", checked);
}

// 4. Intersections of faceted rounds of equal radius.
#[test]
fn a4_faceted_rounds_script() {
    ok(include_str!("../../../examples/rounds.clay"));
    for (na, nb, ang) in [(120, 123, 0.1), (128, 128, 0.0), (124, 120, 0.3), (96, 97, 0.05)] {
        let src = format!("part i = cyl(450, 100, seg={na}) & cyl(450, 300, seg={nb}).rotate(z={ang}).move(z=-100)\npart u = cyl(450, 100, seg={na}) + cyl(450, 100, seg={nb}).rotate(z={ang})\n");
        let m = ok(&src);
        part(&m, "i");
        part(&m, "u");
    }
}

// 5. Disc with a hole and a bevelled rim, in both orders and with a boss.
#[test]
fn a5_disc_bevel_script() {
    let m = ok(include_str!("../../../examples/disc.clay"));
    let a = part(&m, "hole_first");
    let b = part(&m, "bevel_first");
    let c = part(&m, "with_boss");
    assert!((a.volume() - b.volume()).abs() < 1e-6 * a.volume());
    // The bevel removes a ring of triangular cross-section 0.8 x 0.8 / 2 on
    // the top and bottom rims (a 96-gon of radius 32).
    let plain = ok("set seg = 96\npart d = cyl(32, 4) - cyl(6, 10, seg=48).move(15, 0, -3)\n");
    let d = part(&plain, "d").volume();
    let apothem = 32.0 * m::cos(std::f64::consts::PI / 96.0);
    let removed = 2.0 * 0.5 * 0.8 * 0.8 * 96.0 * 2.0 * (apothem - 0.8 / 3.0) * m::tan(std::f64::consts::PI / 96.0);
    assert!(((d - a.volume()) - removed).abs() < 0.01 * removed, "{} vs {}", d - a.volume(), removed);
    assert!(c.volume() > a.volume());
    // The boss rim is bevelled too, and the junction stays sharp.
    let boss = ok("set seg = 96\npart e = cyl(32, 4) - cyl(6, 10, seg=48).move(15, 0, -3) + cyl(8, 6).move(-12, 0, 4)\n");
    assert!(part(&boss, "e").volume() > c.volume());
}

// 6a. Human figure from 100 ellipsoids blended into one skin.
#[test]
fn a6_figure_script() {
    let t = Instant::now();
    let m = ok(include_str!("../../../examples/figure.clay"));
    eprintln!("figure: {:?}", t.elapsed());
    let f = part(&m, "figure");
    let r = f.report();
    assert_eq!(r.components, 1);
    assert_eq!(r.genus(), 0);
}

// 6b. Sphere fused with a thin curved tube at several resolutions.
#[test]
fn a6_sphere_tube_resolutions() {
    for res in [0.004, 0.005, 0.006, 0.008, 0.01, 0.015] {
        let src = format!(
            "units m\nset res = {res}\nlet path = [for i in 0..41: [0.1 + 0.5 * sin(i * 3), 0, 0.5 - 0.5 * cos(i * 3)]]\npart blob = blend([ball(0.22), tube(path, 0.025)], k=0.03)\n"
        );
        let m = ok(&src);
        let b = part(&m, "blob");
        assert_eq!(b.report().components, 1, "res {}", res);
    }
}

// 7. Asserts, failures that name parts, transactional evaluation.
#[test]
fn a7_assert_and_failures() {
    let src = "part plate = box(10, 10, 2)\nassert plate.volume >= 300, \"plate too light\"\n";
    let e = run(src, &NoHost).result.unwrap_err();
    let txt = e.render(src);
    assert!(txt.contains("line 2") && txt.contains("plate too light") && txt.contains("200") && txt.contains("300"), "{}", txt);

    struct Files;
    impl Host for Files {
        fn read_file(&self, _: &str) -> Result<Vec<u8>, String> {
            // One open triangle: not a solid.
            Ok(b"solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 10 0 0\nvertex 0 10 0\nendloop\nendfacet\nendsolid x\n".to_vec())
        }
    }
    let src = "let plate = box(10, 10, 2)\nlet scan = import(\"scan.stl\")\npart p = plate - scan\n";
    let e = run(src, &Files).result.unwrap_err();
    assert!(e.parts.contains(&"plate".to_string()) && e.parts.contains(&"scan".to_string()), "{:?}", e);
    assert!(e.msg.contains("`scan`"), "{}", e.msg);
    assert_eq!(e.line, 3);
    // Repairing the import is suggested.
    assert!(e.hint.as_deref().unwrap_or("").contains("repair"));
    let _ = ok_with("let p = box(10, 10, 2)\npart q = p\n", &Files);
}
