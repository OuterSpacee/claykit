//! Kernel-level versions of the acceptance cases (the script-level versions
//! are in `acceptance_script.rs`).

use claykit::boolean::union_all;
use claykit::math::{m, Rng, Xform};
use claykit::prim::*;
use claykit::{boolean, BoolOp, Mesh};
use std::time::Instant;

fn solid(m: &Mesh, what: &str) {
    let r = m.report();
    assert!(r.is_solid(), "{}: {}", what, r.problems());
    assert_eq!(r.duplicate_positions, 0, "{}: duplicate positions", what);
}

fn fib_sphere(n: usize, r: f64) -> Vec<[f64; 3]> {
    let ga = std::f64::consts::PI * (3.0 - m::sqrt(5.0));
    (0..n)
        .map(|i| {
            let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let rr = m::sqrt(1.0 - z * z);
            let t = ga * i as f64;
            [r * rr * m::cos(t), r * rr * m::sin(t), r * z]
        })
        .collect()
}

#[test]
fn a1_hollow_sphere_two_holes() {
    let shell = boolean(&sphere(150.0, 96), &sphere(146.0, 96), BoolOp::Difference).unwrap();
    solid(&shell, "shell");
    let pts = [[27.019099381420435, -140.73012566119922, 37.0], [128.77727803391915, -64.51117005739926, 34.04]];
    let mut cur = shell.clone();
    for p in pts {
        cur = boolean(&cur, &sphere(10.5, 16).translate(p), BoolOp::Difference).unwrap();
        solid(&cur, "two holes");
    }
    assert!(cur.volume() < shell.volume());
    // Both at once.
    let cut = union_all(pts.iter().map(|p| sphere(10.5, 16).translate(*p)).collect()).unwrap();
    let both = boolean(&shell, &cut, BoolOp::Difference).unwrap();
    solid(&both, "two holes batched");
    assert!((both.volume() - cur.volume()).abs() < 1e-6 * shell.volume());
}

#[test]
fn a1_lamp_shade_280_holes() {
    let t0 = Instant::now();
    let shell = boolean(&sphere(150.0, 96), &sphere(146.0, 96), BoolOp::Difference).unwrap();
    let holes: Vec<Mesh> = fib_sphere(280, 148.0).into_iter().map(|p| sphere(10.5, 16).translate(p)).collect();
    let cutter = union_all(holes.clone()).unwrap();
    let lamp = boolean(&shell, &cutter, BoolOp::Difference).unwrap();
    let batched = t0.elapsed();
    solid(&lamp, "lamp batched");
    assert_eq!(lamp.report().genus(), 279, "a sphere shell with 280 through-holes has genus 279");
    // One cut at a time gives the same solid. All 280 take about a minute, so
    // the default run checks the first 40; set CLAYKIT_LONG=1 for all of them.
    let n = if std::env::var("CLAYKIT_LONG").is_ok() { holes.len() } else { 40 };
    let t1 = Instant::now();
    let mut seq = shell.clone();
    for h in &holes[..n] {
        seq = boolean(&seq, h, BoolOp::Difference).unwrap();
        solid(&seq, "lamp sequential");
    }
    let sequential = t1.elapsed();
    let first = boolean(&shell, &union_all(holes[..n].to_vec()).unwrap(), BoolOp::Difference).unwrap();
    assert!((seq.volume() - first.volume()).abs() < 1e-6 * shell.volume());
    eprintln!("lamp: batched {:?}, {} sequential cuts {:?}, {} triangles", batched, n, sequential, lamp.tri.len());
}

fn mast(tiers: usize) -> (Mesh, Vec<f64>) {
    let (t, a, h) = (0.6, 5.0, 8.0);
    let mut beams = Vec::new();
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0)] {
        beams.push(cuboid(t, t, tiers as f64 * h).translate([sx * a, sy * a, tiers as f64 * h / 2.0]));
    }
    let l = m::hypot(2.0 * a, h);
    let ang = m::deg(m::atan2(h, 2.0 * a));
    for k in 0..tiers {
        let zc = k as f64 * h + h / 2.0;
        for face in 0..4 {
            let turn = Xform::rotate([0.0, 0.0, 1.0], 90.0 * face as f64);
            for s in [1.0, -1.0] {
                let x = Xform::rotate([0.0, 1.0, 0.0], s * ang).then(&Xform::translate([0.0, a, zc])).then(&turn);
                beams.push(cuboid(l, t, t).transform(&x));
            }
            let x = Xform::translate([0.0, a, (k + 1) as f64 * h]).then(&turn);
            beams.push(cuboid(2.0 * a, t, t).transform(&x));
        }
    }
    let mut cur = beams[0].clone();
    let mut vols = Vec::new();
    for (i, b) in beams.iter().enumerate().skip(1) {
        cur = boolean(&cur, b, BoolOp::Union).unwrap_or_else(|e| panic!("beam {}: {}", i, e.msg));
        vols.push(cur.volume());
    }
    (cur, vols)
}

#[test]
fn a2_lattice_mast() {
    let t0 = Instant::now();
    let (m12, _) = mast(12);
    let el = t0.elapsed();
    solid(&m12, "mast 12");
    eprintln!("mast 12 tiers (148 beams): {:?}, {} triangles", el, m12.tri.len());
    let v: Vec<f64> = (1..=4).map(|n| mast(n).0.volume()).collect();
    let d1 = v[1] - v[0];
    // Exact arithmetic is done on a grid of 2^-24 of the model size and every
    // result vertex is rounded to it (moving it by at most half a step), so a
    // tier's volume is exact up to (grid step) x (surface area of one tier).
    let q = claykit::boolean::grid_quantum(&[&m12]);
    let tol = q * m12.area() / 12.0;
    for w in v.windows(2) {
        assert!(((w[1] - w[0]) - d1).abs() < tol, "per-tier volume {:?}, tolerance {}", v, tol);
    }
    let per = (m12.volume() - v[0]) / 11.0;
    assert!((per - d1).abs() < tol, "12-tier growth {} vs {} (tolerance {})", per, d1, tol);
    eprintln!("per-tier volume growth {} m^3, spread within {:.2e} relative", d1, tol / d1);
    // Genus grows by the same amount per tier too.
    let g: Vec<i64> = (1..=3).map(|n| mast(n).0.report().genus()).collect();
    assert_eq!(g[2] - g[1], g[1] - g[0]);
}

fn ngon_area(r: f64, n: usize) -> f64 {
    0.5 * n as f64 * r * r * m::sin(2.0 * std::f64::consts::PI / n as f64)
}

/// Drill 24 blind holes; returns (result, expected volume if holes are disjoint).
fn drill(seed: u64, faces: usize) -> (Mesh, Option<f64>) {
    let (x0, y0, z0) = (18.0, 0.0, 100.0);
    let (sx, sy, sz) = (564.0, 560.0, 18.0);
    let board = cuboid(sx, sy, sz).translate([x0 + sx / 2.0, y0 + sy / 2.0, z0 + sz / 2.0]);
    let mut r = Rng::new(seed);
    let (rad, depth) = (4.0, 9.0);
    let mut cur = board.clone();
    let mut boxes: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for _ in 0..24 {
        let face = r.below(faces as u64);
        let quarter = Xform::rotate([0.0, 0.0, 1.0], 90.0 * r.below(4) as f64);
        let base = cylinder(rad, depth, 25).transform(&quarter);
        let (x, y) = (r.range(x0 + 6.0, x0 + sx - 6.0), r.range(y0 + 6.0, y0 + sy - 6.0));
        let zc = r.range(z0 + 5.0, z0 + sz - 5.0);
        let (cut, lo, hi) = match face {
            0 => (base.translate([x, y, z0 + depth / 2.0]), [x - rad, y - rad, z0], [x + rad, y + rad, z0 + depth]),
            1 => (base.translate([x, y, z0 + sz - depth / 2.0]), [x - rad, y - rad, z0 + sz - depth], [x + rad, y + rad, z0 + sz]),
            2 => {
                let c = base.transform(&Xform::rotate([1.0, 0.0, 0.0], -90.0)).translate([x, y0 + depth / 2.0, zc]);
                (c, [x - rad, y0, zc - rad], [x + rad, y0 + depth, zc + rad])
            }
            _ => {
                let c = base.transform(&Xform::rotate([0.0, 1.0, 0.0], 90.0)).translate([x0 + depth / 2.0, y, zc]);
                (c, [x0, y - rad, zc - rad], [x0 + depth, y + rad, zc + rad])
            }
        };
        cur = boolean(&cur, &cut, BoolOp::Difference).unwrap_or_else(|e| panic!("seed {} : {}", seed, e.msg));
        solid(&cur, &format!("board seed {}", seed));
        boxes.push((lo, hi));
    }
    let disjoint = boxes.iter().enumerate().all(|(i, a)| boxes[i + 1..].iter().all(|b| (0..3).any(|k| a.1[k] < b.0[k] || b.1[k] < a.0[k])));
    let exp = board.volume() - 24.0 * ngon_area(rad, 25) * depth;
    (cur, if disjoint { Some(exp) } else { None })
}

#[test]
fn a3_board_holes_one_face() {
    let mut checked = 0;
    for seed in 0..100 {
        let (m, exp) = drill(seed, 1);
        if let Some(e) = exp {
            assert!((m.volume() - e).abs() < 1e-6 * e, "seed {}: {} vs {}", seed, m.volume(), e);
            checked += 1;
        }
    }
    assert!(checked > 50);
}

#[test]
fn a3_board_holes_four_faces() {
    let mut checked = 0;
    for seed in 1000..1100 {
        let (m, exp) = drill(seed, 4);
        if let Some(e) = exp {
            assert!((m.volume() - e).abs() < 1e-6 * e, "seed {}: {} vs {}", seed, m.volume(), e);
            checked += 1;
        }
    }
    // Side faces are narrow strips, so many chains contain overlapping holes.
    assert!(checked >= 20, "{}", checked);
}

#[test]
fn a4_faceted_rounds_intersection() {
    for &na in &[120usize, 124, 128] {
        for &nb in &[120usize, 123, 128] {
            for &ang in &[0.0, 0.05, 0.1, 0.2, 0.3] {
                let a = cylinder(450.0, 100.0, na);
                let b = cylinder(450.0, 300.0, nb).transform(&Xform::rotate([0.0, 0.0, 1.0], ang));
                let i = boolean(&a, &b, BoolOp::Intersection).unwrap_or_else(|e| panic!("{} {} {}: {}", na, nb, ang, e.msg));
                solid(&i, &format!("rounds {} {} {}", na, nb, ang));
                // Flush bases as well (coplanar caps).
                let b2 = cylinder(450.0, 100.0, nb).transform(&Xform::rotate([0.0, 0.0, 1.0], ang));
                let i2 = boolean(&a, &b2, BoolOp::Intersection).unwrap();
                solid(&i2, "flush rounds");
                let u2 = boolean(&a, &b2, BoolOp::Union).unwrap();
                solid(&u2, "flush rounds union");
                let tol = 1e-6 * a.volume();
                assert!(i2.volume() <= a.volume() + tol && u2.volume() >= a.volume() - tol);
            }
        }
    }
    // Perpendicular cylinders of the same radius (Steinmetz solid): sliver-heavy.
    let a = cylinder(1.0, 4.0, 64);
    let b = cylinder(1.0, 4.0, 64).transform(&Xform::rotate([1.0, 0.0, 0.0], 90.0));
    let s = boolean(&a, &b, BoolOp::Intersection).unwrap();
    solid(&s, "steinmetz");
    assert!((s.volume() - 16.0 / 3.0).abs() < 0.05, "{}", s.volume());
}

// 5. Disc r32 h4 (96 segments), hole r6 at (15, 0), 0.8 bevel on the outer
// rim, in either order, and with a second cylinder on top.
#[test]
fn a5_disc_bevel_either_order() {
    use claykit::ops::{edge_round, EdgeSel};
    let outer = EdgeSel::parse("outer").unwrap();
    let disc = cylinder(32.0, 4.0, 96);
    let hole = cylinder(6.0, 10.0, 48).translate([15.0, 0.0, -3.0]);
    let a = edge_round(&boolean(&disc, &hole, BoolOp::Difference).unwrap(), 0.8, &outer, false, 1).unwrap();
    let b = boolean(&edge_round(&disc, 0.8, &outer, false, 1).unwrap(), &hole, BoolOp::Difference).unwrap();
    solid(&a, "hole first");
    solid(&b, "bevel first");
    assert!((a.volume() - b.volume()).abs() < 1e-6 * a.volume(), "{} vs {}", a.volume(), b.volume());
    assert_eq!(a.report().genus(), 1);
    let boss = cylinder(8.0, 6.0, 96).translate([-12.0, 0.0, 4.0]);
    let c = boolean(&boolean(&disc, &hole, BoolOp::Difference).unwrap(), &boss, BoolOp::Union).unwrap();
    let c = edge_round(&c, 0.8, &outer, false, 1).unwrap();
    solid(&c, "with boss");
    assert!(c.volume() > a.volume());
}

// 6. Organic: sphere 0.22 fused with a tube of radius 0.025 at several mesh
// resolutions; one closed manifold piece every time.
#[test]
fn a6_sphere_tube_fields() {
    use claykit::sdf::Field;
    use std::rc::Rc;
    let path: Vec<[f64; 3]> = (0..41)
        .map(|i| {
            let a = 3.0 * i as f64;
            [0.1 + 0.5 * m::sin(a.to_radians()), 0.0, 0.5 - 0.5 * m::cos(a.to_radians())]
        })
        .collect();
    let n = path.len();
    let f = Field::blend(0.03, vec![Rc::new(Field::sphere(0.22)), Rc::new(Field::tube(path, vec![0.025; n]))]);
    for res in [0.004, 0.005, 0.006, 0.008, 0.01, 0.015] {
        let mesh = f.mesh(res).unwrap();
        solid(&mesh, &format!("res {}", res));
        let r = mesh.report();
        assert_eq!(r.components, 1, "res {}", res);
        assert_eq!(r.genus(), 0, "res {}", res);
    }
}
