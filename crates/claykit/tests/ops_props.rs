//! Property tests for modeling operations: every result must be a closed,
//! consistently oriented 2-manifold without NaN, and simple volume
//! identities must hold.

use claykit::math::{Rng, Xform};
use claykit::ops::{self, EdgeSel};
use claykit::prim::*;
use claykit::sdf::Field;
use claykit::Mesh;
use std::rc::Rc;

fn solid(m: &Mesh, what: &str) {
    let r = m.report();
    assert!(r.is_solid(), "{}: {}", what, r.problems());
    assert_eq!(r.nan, 0, "{}", what);
}

#[test]
fn chamfer_and_fillet_random_boxes() {
    let mut r = Rng::new(7);
    for case in 0..150 {
        let (x, y, z) = (r.range(5.0, 40.0), r.range(5.0, 40.0), r.range(5.0, 40.0));
        let b = cuboid(x, y, z).transform(&Xform::rotate([0.0, 0.0, 1.0], r.range(0.0, 90.0)));
        let d = r.range(0.2, 0.45) * x.min(y).min(z);
        let sel = ["all", "top", "vertical", "top, bottom", "z>0", "horizontal"][r.below(6) as usize];
        let fillet = r.below(2) == 0;
        let out = ops::edge_round(&b, d, &EdgeSel::parse(sel).unwrap(), fillet, 6).unwrap_or_else(|e| panic!("case {} {} {}: {}", case, sel, d, e));
        solid(&out, &format!("case {} {}", case, sel));
        assert!(
            out.volume() < b.volume() && out.volume() > 0.3 * b.volume(),
            "case {} {} d={} fillet={}: {} of {}",
            case,
            sel,
            d,
            fillet,
            out.volume(),
            b.volume()
        );
    }
}

#[test]
fn chamfer_volume_identity() {
    // A chamfer of size d on the 4 top edges of a box removes 4 prisms of
    // cross-section d^2/2 minus the corner overlaps (4 pyramids of d^3/3,
    // counted twice).
    for &(x, y, z, d) in &[(20.0, 30.0, 10.0, 2.0), (50.0, 10.0, 8.0, 1.5), (7.0, 7.0, 7.0, 3.0)] {
        let b = cuboid(x, y, z);
        let out = ops::edge_round(&b, d, &EdgeSel::parse("top").unwrap(), false, 1).unwrap();
        let removed = 0.5 * d * d * 2.0 * (x + y) - 4.0 * d * d * d / 3.0;
        assert!(((b.volume() - out.volume()) - removed).abs() < 1e-6 * b.volume(), "{} vs {}", b.volume() - out.volume(), removed);
    }
}

#[test]
fn fillet_cylinder_rims() {
    for seg in [24usize, 48, 96] {
        let c = cylinder(10.0, 6.0, seg);
        let out = ops::edge_round(&c, 1.5, &EdgeSel::parse("outer").unwrap(), true, 8).unwrap();
        solid(&out, "fillet rims");
        // Close to the analytic value for a round disc.
        let pi = std::f64::consts::PI;
        let ring = (1.0 - pi / 4.0) * 1.5 * 1.5;
        let removed = 2.0 * ring * 2.0 * pi * (10.0 - 1.5 * (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi));
        let lost = c.volume() - out.volume();
        assert!((lost - removed).abs() < 0.03 * removed + 0.02 * c.volume() / seg as f64, "seg {}: {} vs {}", seg, lost, removed);
    }
}

/// Volume of an a x b x c box with every edge rounded by r.
fn rounded_box(x: f64, y: f64, z: f64, r: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let (a, b, c) = (x - 2.0 * r, y - 2.0 * r, z - 2.0 * r);
    a * b * c + 2.0 * r * (a * b + b * c + c * a) + pi * r * r * (a + b + c) + 4.0 / 3.0 * pi * r * r * r
}

#[test]
fn fillet_box_corners_are_sphere_patches() {
    for &(x, y, z, r, turn) in &[(30.0, 20.0, 16.0, 4.0, 0.0), (12.0, 40.0, 9.0, 2.5, 33.0), (10.0, 10.0, 10.0, 4.5, 71.0)] {
        let b = cuboid(x, y, z).transform(&Xform::rotate([0.0, 0.0, 1.0], turn));
        let out = ops::edge_round(&b, r, &EdgeSel::parse("all").unwrap(), true, 24).unwrap();
        solid(&out, "rounded box");
        let want = rounded_box(x, y, z, r);
        assert!((out.volume() - want).abs() < 0.004 * want, "{:?}: {} vs {}", (x, y, z, r), out.volume(), want);
        // Corners are sphere patches: no point is farther from the centre
        // than the inset corner plus r (a crease between the edge rounds
        // would reach farther).
        let bb = out.bbox();
        let c = [(bb.min[0] + bb.max[0]) / 2.0, (bb.min[1] + bb.max[1]) / 2.0, (bb.min[2] + bb.max[2]) / 2.0];
        let far = out.pos.iter().map(|p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt()).fold(0.0, f64::max);
        let limit = ((x / 2.0 - r).powi(2) + (y / 2.0 - r).powi(2) + (z / 2.0 - r).powi(2)).sqrt() + r;
        assert!(far <= limit + 1e-6 * x.max(y).max(z), "{:?}: {} vs {}", (x, y, z, r), far, limit);
    }
}

#[test]
fn concave_fillets_and_chamfers() {
    let pi = std::f64::consts::PI;
    let up = |m: Mesh, z: f64| m.transform(&Xform::translate([0.0, 0.0, z]));
    // A block on a plate: the foot of the block is an inside loop.
    let m = claykit::boolean(&cuboid(60.0, 40.0, 6.0), &up(cuboid(20.0, 14.0, 12.0), 6.0), claykit::BoolOp::Union).unwrap();
    for (fillet, r) in [(true, 3.0), (false, 2.0)] {
        let out = ops::edge_round(&m, r, &EdgeSel::parse("concave").unwrap(), fillet, 16).unwrap();
        solid(&out, "block foot");
        let per = if fillet { (1.0 - pi / 4.0) * r * r } else { 0.5 * r * r };
        let added = out.volume() - m.volume();
        let run = 2.0 * (20.0 + 14.0);
        assert!(added > 0.98 * per * run && added < per * (run + 8.0 * r), "fillet={}: added {} for {} per mm", fillet, added, per);
    }
    // A pocket: floor loop, vertical inside edges and three-edge inside
    // corners. The pocket is 12 deep (boxes are centred), so the air left is
    // half of a 30 x 20 x 24 box rounded all over.
    let block = cuboid(60.0, 40.0, 16.0);
    let m = claykit::boolean(&block, &up(cuboid(30.0, 20.0, 20.0), 6.0), claykit::BoolOp::Difference).unwrap();
    let out = ops::edge_round(&m, 3.0, &EdgeSel::parse("concave").unwrap(), true, 24).unwrap();
    solid(&out, "pocket");
    let air = block.volume() - out.volume();
    let want = rounded_box(30.0, 20.0, 24.0, 3.0) / 2.0;
    assert!((air - want).abs() < 0.004 * want, "pocket air {} vs {}", air, want);
    // A wall lower than the rounding: a clear error naming the edge.
    let low = claykit::boolean(&cuboid(40.0, 40.0, 4.0), &up(cuboid(2.0, 40.0, 4.0), 2.0), claykit::BoolOp::Union).unwrap();
    let e = ops::edge_round(&low, 3.0, &EdgeSel::parse("concave").unwrap(), true, 8).unwrap_err();
    assert!(e.contains("does not fit on the concave edge from ["), "{}", e);
}

#[test]
fn shell_random_boxes_and_blobs() {
    let mut r = Rng::new(11);
    for case in 0..12 {
        let (x, y, z) = (r.range(20.0, 40.0), r.range(20.0, 40.0), r.range(20.0, 40.0));
        let t = r.range(1.0, 3.0);
        let f = Rc::new(Field::from_mesh(&cuboid(x, y, z)));
        let open = ["", "top", "bottom", "left", "front"][r.below(5) as usize];
        let s = ops::shell(&f, t, open, t / 2.0).unwrap_or_else(|e| panic!("case {}: {}", case, e));
        solid(&s, &format!("shell {}", case));
        let inner = if open.is_empty() { (x - 2.0 * t) * (y - 2.0 * t) * (z - 2.0 * t) } else { (x - 2.0 * t) * (y - 2.0 * t) * (z - 2.0 * t) + 0.0 };
        let want = x * y * z - inner;
        // The cavity is meshed at resolution t/2: allow a few percent.
        if open.is_empty() {
            assert!((s.volume() - want).abs() < 0.08 * want, "case {}: {} vs {}", case, s.volume(), want);
        } else {
            assert!(s.volume() < want, "case {}: open shell must be lighter", case);
        }
    }
    let blob =
        Rc::new(Field::blend(2.0, vec![Rc::new(Field::sphere(10.0)), Rc::new(Rc::new(Field::sphere(7.0)).transformed(&Xform::translate([12.0, 0.0, 0.0])))]));
    let s = ops::shell(&blob, 1.5, "top", 0.6).unwrap();
    solid(&s, "blob shell");
}

#[test]
fn sdf_meshes_closed_at_many_resolutions() {
    let mut r = Rng::new(5);
    for case in 0..40 {
        let n = 2 + r.below(6) as usize;
        let items: Vec<Rc<Field>> = (0..n)
            .map(|_| {
                let e = Field::ellipsoid([r.range(1.0, 5.0), r.range(1.0, 5.0), r.range(1.0, 5.0)]);
                Rc::new(Rc::new(e).transformed(&Xform::translate([r.range(-6.0, 6.0), r.range(-6.0, 6.0), r.range(-6.0, 6.0)])))
            })
            .collect();
        let f = Field::blend(r.range(0.0, 2.0), items);
        let res = r.range(0.15, 1.2);
        let m = f.mesh(res).unwrap();
        solid(&m, &format!("sdf case {} res {}", case, res));
    }
}

#[test]
fn decimate_keeps_solids_valid() {
    let f = Field::blend(1.0, vec![Rc::new(Field::sphere(5.0)), Rc::new(Field::capsule([0.0, 0.0, 0.0], [9.0, 0.0, 0.0], 2.0))]);
    let m = f.mesh(0.25).unwrap();
    for ratio in [0.5, 0.2, 0.05] {
        let target = (m.tri.len() as f64 * ratio) as usize;
        let d = ops::decimate(&m, target);
        solid(&d, &format!("decimate {}", ratio));
        assert!(d.tri.len() <= target + 2 || ratio < 0.1, "{} > {}", d.tri.len(), target);
        assert!((d.volume() - m.volume()).abs() < 0.05 * m.volume(), "ratio {}: {} vs {}", ratio, d.volume(), m.volume());
    }
    let s = sphere(10.0, 64);
    let d = ops::decimate(&s, 400);
    solid(&d, "decimated sphere");
}

#[test]
fn repair_fixes_common_damage() {
    let good = cylinder(5.0, 8.0, 32);
    // Unweld everything, flip a third of the triangles, drop two triangles
    // and add a duplicate.
    let mut bad = Mesh::new();
    for (i, t) in good.tri.iter().enumerate() {
        if i == 3 || i == 40 {
            continue;
        }
        let s = bad.pos.len() as u32;
        for &v in t {
            bad.pos.push(good.pos[v as usize]);
        }
        bad.tri.push(if i % 3 == 0 { [s, s + 2, s + 1] } else { [s, s + 1, s + 2] });
    }
    let dup = bad.tri[10];
    bad.tri.push(dup);
    assert!(!bad.report().is_solid());
    let (fixed, notes) = ops::repair(&bad);
    solid(&fixed, "repaired");
    assert!(!notes.is_empty());
    assert!((fixed.volume() - good.volume()).abs() < 0.02 * good.volume(), "{} vs {}", fixed.volume(), good.volume());
    // Inside-out solids are turned right side out.
    let (f2, notes2) = ops::repair(&good.flipped());
    assert!(f2.volume() > 0.0 && notes2.iter().any(|n| n.contains("inside-out")));
}

#[test]
fn sweep_and_loft_volumes() {
    let sq: Vec<[f64; 2]> = vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    // Straight sweep = prism.
    let s = ops::sweep(&sq, &[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0]]).unwrap();
    solid(&s, "straight sweep");
    assert!((s.volume() - 40.0).abs() < 1e-9);
    // A right-angle bend with mitred corners keeps the centre-line volume.
    let s = ops::sweep(&sq, &[[0.0, 0.0, 0.0], [0.0, 0.0, 10.0], [10.0, 0.0, 10.0]]).unwrap();
    solid(&s, "bent sweep");
    assert!((s.volume() - 80.0).abs() < 1e-6, "{}", s.volume());
    // Closed ring.
    let ring = ops::sweep(&sq, &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 0.0]]).unwrap();
    solid(&ring, "ring sweep");
    assert_eq!(ring.report().genus(), 1);
    // Loft between equal squares = prism.
    let l = ops::loft(&[sq.clone(), sq.clone()], &[0.0, 5.0]).unwrap();
    solid(&l, "loft");
    assert!((l.volume() - 20.0).abs() < 1e-9);
}

#[test]
fn clearance_and_section() {
    let a = cuboid(10.0, 10.0, 10.0);
    let b = cuboid(10.0, 10.0, 10.0).translate([13.0, 0.0, 0.0]);
    assert!((ops::clearance(&a, &b) - 3.0).abs() < 1e-9);
    let c = cuboid(2.0, 2.0, 2.0);
    assert_eq!(ops::clearance(&a, &c), 0.0, "nested solids overlap");
    let s = ops::section(&cylinder(5.0, 10.0, 64), 2, 1.0);
    assert_eq!(s.loops, 1);
    assert!((s.area - 0.5 * 64.0 * 25.0 * (2.0 * std::f64::consts::PI / 64.0).sin()).abs() < 1e-9);
    let tube = claykit::boolean(&cylinder(5.0, 10.0, 64), &cylinder(3.0, 20.0, 64), claykit::BoolOp::Difference).unwrap();
    assert_eq!(ops::section(&tube, 2, 0.0).loops, 2);
}

type Outline = Vec<[f64; 2]>;

fn l_shape() -> Vec<[f64; 2]> {
    vec![[0.0, 0.0], [20.0, 0.0], [20.0, 5.0], [5.0, 5.0], [5.0, 15.0], [0.0, 15.0]]
}

fn rect(w: f64, h: f64) -> Vec<[f64; 2]> {
    vec![[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]]
}

fn area(p: &[[f64; 2]]) -> f64 {
    claykit::poly2d::signed_area(p).abs()
}

fn loft_ok(profiles: &[Vec<[f64; 2]>], zs: &[f64], what: &str) -> Mesh {
    let l = ops::loft(profiles, zs).unwrap_or_else(|e| panic!("{}: {}", what, e));
    solid(&l, what);
    assert_eq!(claykit::selfx::self_intersections(&l, 1), 0, "{}", what);
    l
}

#[test]
fn loft_keeps_every_profile_vertex() {
    let circle = claykit::poly2d::circle;
    let cases: Vec<(Vec<Outline>, Vec<f64>)> = vec![
        (vec![rect(10.0, 30.0), rect(10.0, 30.0)], vec![0.0, 10.0]),
        (vec![rect(20.0, 20.0), rect(10.0, 30.0)], vec![0.0, 10.0]),
        (vec![l_shape(), l_shape()], vec![0.0, 7.0]),
        (vec![rect(10.0, 30.0), circle(8.0, 48)], vec![0.0, 10.0]),
        (vec![circle(10.0, 6), rect(12.0, 12.0)], vec![0.0, 10.0]),
        (vec![rect(20.0, 20.0), circle(8.0, 40), circle(12.0, 5), rect(10.0, 30.0)], vec![0.0, 10.0, 20.0, 30.0]),
        (vec![circle(10.0, 128), circle(8.0, 125)], vec![0.0, 10.0]),
    ];
    for (i, (profiles, zs)) in cases.iter().enumerate() {
        let l = loft_ok(profiles, zs, &format!("case {}", i));
        for (p, &z) in profiles.iter().zip(zs) {
            for q in p {
                assert!(l.pos.iter().any(|v| v[0] == q[0] && v[1] == q[1] && v[2] == z), "case {}: corner {:?} at z={} is missing", i, q, z);
            }
        }
    }
}

#[test]
fn loft_of_a_profile_to_its_copy_is_a_prism() {
    let circle = claykit::poly2d::circle;
    for (name, p) in [("rect", rect(10.0, 30.0)), ("L", l_shape()), ("ngon", circle(10.0, 7)), ("circle", circle(8.0, 48))] {
        let l = loft_ok(&[p.clone(), p.clone()], &[0.0, 10.0], name);
        let want = area(&p) * 10.0;
        assert!((l.volume() - want).abs() < 1e-9 * want, "{}: {} vs {}", name, l.volume(), want);
        for z in [1e-3, 5.0, 10.0 - 1e-3] {
            let s = ops::section(&l, 2, z).area;
            assert!((s - area(&p)).abs() < 1e-9 * area(&p), "{} at z={}: {} vs {}", name, z, s, area(&p));
        }
        // A prism has flat sides: no rows between the ends.
        assert!(l.pos.iter().all(|v| v[2] == 0.0 || v[2] == 10.0), "{}", name);
    }
    // Moved and scaled copies give exact frusta (corner to corner).
    let a = rect(20.0, 20.0);
    let l = loft_ok(&[a.clone(), rect(10.0, 30.0)], &[0.0, 10.0], "rect to rect");
    let want = 10.0 / 6.0 * (400.0 + 4.0 * 15.0 * 25.0 + 300.0);
    assert!((l.volume() - want).abs() < 1e-9 * want, "{} vs {}", l.volume(), want);
}

#[test]
fn loft_end_sections_match_the_profiles() {
    let circle = claykit::poly2d::circle;
    let cases = [
        (rect(10.0, 30.0), circle(8.0, 48)),
        (circle(10.0, 6), rect(12.0, 12.0)),
        (rect(20.0, 20.0), rect(10.0, 30.0)),
        (l_shape(), circle(6.0, 32)),
        (circle(10.0, 4), rect(14.0, 14.0)),
    ];
    for (i, (a, b)) in cases.iter().enumerate() {
        let l = loft_ok(&[a.clone(), b.clone()], &[0.0, 10.0], &format!("case {}", i));
        let (s0, s1) = (ops::section(&l, 2, 1e-4).area, ops::section(&l, 2, 10.0 - 1e-4).area);
        assert!((s0 - area(a)).abs() < 1e-3 * area(a), "case {}: bottom {} vs {}", i, s0, area(a));
        assert!((s1 - area(b)).abs() < 1e-3 * area(b), "case {}: top {} vs {}", i, s1, area(b));
    }
}

#[test]
fn loft_between_different_outlines_has_little_twist() {
    let circle = claykit::poly2d::circle;
    // Little twist: the section half way is no smaller than both ends (a
    // twisted ruled surface pinches in the middle).
    let cases = [
        (rect(20.0, 20.0), circle(11.0, 48)),
        (circle(10.0, 6), rect(14.0, 14.0)),
        (circle(10.0, 4), rect(14.142, 14.142)),
        (circle(10.0, 64), circle(10.0, 60)),
        (rect(10.0, 30.0), circle(9.0, 40)),
    ];
    for (i, (a, b)) in cases.iter().enumerate() {
        let l = loft_ok(&[a.clone(), b.clone()], &[0.0, 10.0], &format!("case {}", i));
        let mid = ops::section(&l, 2, 5.0).area;
        assert!(mid >= 0.99 * area(a).min(area(b)), "case {}: {} in the middle, {} and {} at the ends", i, mid, area(a), area(b));
    }
    // Several profiles in a row.
    loft_ok(&[circle(30.0, 72), circle(42.0, 6), circle(22.0, 72), circle(28.0, 72)], &[0.0, 60.0, 120.0, 160.0], "vase");
}

#[test]
fn loft_is_deterministic() {
    let circle = claykit::poly2d::circle;
    let p = [rect(10.0, 30.0), circle(8.0, 40), l_shape()];
    let a = ops::loft(&p, &[0.0, 5.0, 12.0]).unwrap();
    let b = ops::loft(&p, &[0.0, 5.0, 12.0]).unwrap();
    assert_eq!(a.pos, b.pos);
    assert_eq!(a.tri, b.tri);
}

#[test]
fn roundings_too_large_or_too_small_are_errors() {
    // Too large: would have emptied the box, or rounded it into something
    // else; the limit is half the face width when both sides are rounded.
    let b = cuboid(10.0, 10.0, 10.0);
    for (d, fillet) in [(50.0, true), (6.0, true), (50.0, false), (5.0, false)] {
        let e = ops::edge_round_detailed(&b, d, &EdgeSel::parse("vertical").unwrap(), fillet, 8).unwrap_err();
        assert_eq!(e.size.map(|s| s.0), Some(true), "{}", e.msg);
        assert!((e.size.unwrap().1 - 5.0).abs() < 1e-9, "{}", e.msg);
        assert!(e.msg.contains("does not fit on the convex edge from ["), "{}", e.msg);
    }
    let ok = ops::edge_round(&b, 4.9, &EdgeSel::parse("vertical").unwrap(), true, 8).unwrap();
    solid(&ok, "4.9 of 5");
    // A wall lower than the rounding, and a plate rounded on both sides.
    let e = ops::edge_round_detailed(&cylinder(5.0, 2.0, 48), 3.0, &EdgeSel::parse("top").unwrap(), true, 8).unwrap_err();
    assert!((e.size.unwrap().1 - 2.0).abs() < 1e-6, "{}", e.msg);
    let e = ops::edge_round_detailed(&cuboid(10.0, 10.0, 2.0), 1.5, &EdgeSel::parse("all").unwrap(), true, 8).unwrap_err();
    assert!((e.size.unwrap().1 - 1.0).abs() < 1e-9, "{}", e.msg);
    // Too small to change anything.
    let e = ops::edge_round_detailed(&b, 1e-5, &EdgeSel::parse("vertical").unwrap(), true, 8).unwrap_err();
    assert_eq!(e.size.map(|s| s.0), Some(false), "{}", e.msg);
}
