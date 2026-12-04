fn random_solid(r: &mut Rng, snap: bool) -> Mesh {
    let pick = r.below(5);
    let s = |r: &mut Rng| if snap { (r.below(4) + 1) as f64 * 0.5 } else { r.range(0.3, 2.0) };
    let mut m = match pick {
        0 => cuboid(s(r), s(r), s(r)),
        1 => cylinder(s(r) * 0.5, s(r), [3, 4, 6, 8, 16, 25][r.below(6) as usize]),
        2 => sphere(s(r) * 0.6, [4, 6, 8, 12, 16][r.below(5) as usize]),
        3 => cone(s(r) * 0.6, s(r) * 0.3 * r.below(2) as f64, s(r), [5, 8, 12][r.below(3) as usize]),
        _ => torus(s(r) * 0.6 + 0.4, 0.25, [6, 8, 12][r.below(3) as usize], 6),
    };
    let rot = if snap {
        Xform::rotate_xyz([90.0 * r.below(4) as f64, 90.0 * r.below(4) as f64, 45.0 * r.below(8) as f64])
    } else {
        Xform::rotate([r.range(-1.0, 1.0), r.range(-1.0, 1.0), r.range(-1.0, 1.0) + 0.01], r.range(0.0, 360.0))
    };
    let t = if snap {
        [r.below(5) as f64 * 0.25 - 0.5, r.below(5) as f64 * 0.25 - 0.5, r.below(5) as f64 * 0.25 - 0.5]
    } else {
        [r.range(-0.8, 0.8), r.range(-0.8, 0.8), r.range(-0.8, 0.8)]
    };
    m = m.transform(&rot.then(&Xform::translate(t)));
    m
}

