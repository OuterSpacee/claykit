//! Property tests: random solids, every result must be a valid closed
//! manifold, and volumes must satisfy the inclusion-exclusion identities.

use claykit::math::{Rng, Xform};
use claykit::prim::*;
use claykit::{boolean, BoolOp, Mesh};

include!("common/fuzz_gen.rs");

fn run_case(seed: u64) {
    let mut r = Rng::new(seed);
    let snap = seed.is_multiple_of(2);
    let a = random_solid(&mut r, snap);
    let b = if r.below(6) == 0 {
        // Same shape slightly rotated or identical: near-coplanar stress.
        let ang = [0.0, 1e-7, 1e-4, 0.1][r.below(4) as usize];
        a.transform(&Xform::rotate([0.0, 0.0, 1.0], ang))
    } else {
        random_solid(&mut r, snap)
    };
    let ctx = |op: &str, e: String| panic!("seed {} {}: {}", seed, op, e);
    let u = boolean(&a, &b, BoolOp::Union).unwrap_or_else(|e| ctx("union", e.msg));
    let i = boolean(&a, &b, BoolOp::Intersection).unwrap_or_else(|e| ctx("intersection", e.msg));
    let d = boolean(&a, &b, BoolOp::Difference).unwrap_or_else(|e| ctx("difference", e.msg));
    for (name, m) in [("union", &u), ("intersection", &i), ("difference", &d)] {
        let rep = m.report();
        assert!(rep.is_solid(), "seed {} {}: {}", seed, name, rep.problems());
    }
    let (va, vb) = (a.volume(), b.volume());
    let tol = 1e-6 * (va + vb) + 1e-9;
    for (name, m) in [("union", &u), ("intersection", &i), ("difference", &d)] {
        assert!(m.volume() >= -tol, "seed {} {} negative volume", seed, name);
    }
    let (vu, vi, vd) = (u.volume(), i.volume(), d.volume());
    assert!((vu - (va + vb - vi)).abs() < tol, "seed {}: union {} vs {}", seed, vu, va + vb - vi);
    assert!((vd - (va - vi)).abs() < tol, "seed {}: diff {} vs {}", seed, vd, va - vi);
}

#[test]
fn fuzz_booleans_3000() {
    for seed in 0..3000 {
        run_case(seed);
    }
}

#[test]
#[ignore]
fn fuzz_booleans_long() {
    let n: u64 = std::env::var("FUZZ_N").ok().and_then(|s| s.parse().ok()).unwrap_or(50_000);
    for seed in 3000..3000 + n {
        run_case(seed);
    }
}
