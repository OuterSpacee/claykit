use claykit::math::Xform;
use claykit::prim::*;
use claykit::{boolean, BoolOp, Mesh};

fn check(m: &Mesh) {
    let r = m.report();
    assert!(r.is_solid(), "not solid: {:?}", r);
}

#[test]
fn boxes_overlap() {
    let a = cuboid(2.0, 2.0, 2.0);
    let b = cuboid(2.0, 2.0, 2.0).translate([1.0, 1.0, 1.0]);
    let u = boolean(&a, &b, BoolOp::Union).unwrap();
    let i = boolean(&a, &b, BoolOp::Intersection).unwrap();
    let d = boolean(&a, &b, BoolOp::Difference).unwrap();
    check(&u);
    check(&i);
    check(&d);
    assert!((u.volume() - 15.0).abs() < 1e-9, "{}", u.volume());
    assert!((i.volume() - 1.0).abs() < 1e-9);
    assert!((d.volume() - 7.0).abs() < 1e-9);
}

#[test]
fn identical_and_flush() {
    let a = cuboid(2.0, 2.0, 2.0);
    let u = boolean(&a, &a, BoolOp::Union).unwrap();
    check(&u);
    assert!((u.volume() - 8.0).abs() < 1e-9);
    let d = boolean(&a, &a, BoolOp::Difference).unwrap();
    assert!(d.is_empty());
    // Flush pocket from the top.
    let b = cuboid(1.0, 1.0, 1.0).translate([0.0, 0.0, 0.5]);
    let d = boolean(&a, &b, BoolOp::Difference).unwrap();
    check(&d);
    assert!((d.volume() - 7.0).abs() < 1e-9);
    // Stacked boxes sharing a face.
    let c = cuboid(2.0, 2.0, 2.0).translate([0.0, 0.0, 2.0]);
    let u = boolean(&a, &c, BoolOp::Union).unwrap();
    check(&u);
    assert!((u.volume() - 16.0).abs() < 1e-9);
    assert_eq!(u.report().components, 1);
}

#[test]
fn sphere_cylinder() {
    let a = sphere(1.0, 32);
    let b = cylinder(0.5, 3.0, 24).transform(&Xform::rotate([1.0, 0.3, 0.0], 30.0));
    for op in [BoolOp::Union, BoolOp::Intersection, BoolOp::Difference] {
        let r = boolean(&a, &b, op).unwrap();
        check(&r);
    }
}
