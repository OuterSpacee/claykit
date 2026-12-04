//! Primitive solids. Box, cylinder, cone, sphere and torus are centered on the
//! origin; extrusions start at z = 0; revolutions turn around the z axis.

use crate::math::m;
use crate::mesh::Mesh;
use crate::poly2d::{self, P2};

fn ring(r: f64, z: f64, seg: usize) -> Vec<[f64; 3]> {
    (0..seg)
        .map(|i| {
            let (s, c) = m::sincos_deg(360.0 * i as f64 / seg as f64);
            [r * c, r * s, z]
        })
        .collect()
}

/// Make a closed mesh face outward (flip if its signed volume is negative).
pub fn orient_outward(mut mesh: Mesh) -> Mesh {
    if mesh.volume() < 0.0 {
        for t in &mut mesh.tri {
            t.swap(1, 2);
        }
    }
    mesh
}

pub fn cuboid(sx: f64, sy: f64, sz: f64) -> Mesh {
    let (x, y, z) = (sx * 0.5, sy * 0.5, sz * 0.5);
    let pos = vec![[-x, -y, -z], [x, -y, -z], [x, y, -z], [-x, y, -z], [-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z]];
    let tri = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    Mesh { pos, tri }
}

/// Frustum along z from -h/2 (radius r1) to +h/2 (radius r2). Radii may be 0.
pub fn cone(r1: f64, r2: f64, h: f64, seg: usize) -> Mesh {
    let seg = seg.max(3);
    let mut mesh = Mesh::new();
    let z0 = -h * 0.5;
    let z1 = h * 0.5;

    let bottom: Vec<u32> = if r1 > 0.0 {
        let s = mesh.pos.len() as u32;
        mesh.pos.extend(ring(r1, z0, seg));
        (s..s + seg as u32).collect()
    } else {
        mesh.pos.push([0.0, 0.0, z0]);
        vec![mesh.pos.len() as u32 - 1; seg]
    };
    let top: Vec<u32> = if r2 > 0.0 {
        let s = mesh.pos.len() as u32;
        mesh.pos.extend(ring(r2, z1, seg));
        (s..s + seg as u32).collect()
    } else {
        mesh.pos.push([0.0, 0.0, z1]);
        vec![mesh.pos.len() as u32 - 1; seg]
    };
    for j in 0..seg {
        let k = (j + 1) % seg;
        let (b0, b1, t0, t1) = (bottom[j], bottom[k], top[j], top[k]);
        if b0 != b1 {
            mesh.tri.push([b0, b1, t1]);
        }
        if t0 != t1 {
            mesh.tri.push([b0, t1, t0]);
        }
    }
    if r1 > 0.0 {
        mesh.pos.push([0.0, 0.0, z0]);
        let c = mesh.pos.len() as u32 - 1;
        for j in 0..seg {
            mesh.tri.push([c, bottom[(j + 1) % seg], bottom[j]]);
        }
    }
    if r2 > 0.0 {
        mesh.pos.push([0.0, 0.0, z1]);
        let c = mesh.pos.len() as u32 - 1;
        for j in 0..seg {
            mesh.tri.push([c, top[j], top[(j + 1) % seg]]);
        }
    }
    mesh
}

pub fn cylinder(r: f64, h: f64, seg: usize) -> Mesh {
    cone(r, r, h, seg)
}

/// UV sphere with `seg` segments around and `seg/2` rings.
pub fn sphere(r: f64, seg: usize) -> Mesh {
    let seg = seg.max(4);
    let rings = (seg / 2).max(2);
    let mut mesh = Mesh::new();
    mesh.pos.push([0.0, 0.0, r]);
    for i in 1..rings {
        let (s, c) = m::sincos_deg(180.0 * i as f64 / rings as f64);
        mesh.pos.extend(ring(r * s, r * c, seg));
    }
    mesh.pos.push([0.0, 0.0, -r]);
    let south = mesh.pos.len() as u32 - 1;
    let v = |i: usize, j: usize| -> u32 { 1 + ((i - 1) * seg + (j % seg)) as u32 };
    for j in 0..seg {
        mesh.tri.push([0, v(1, j), v(1, j + 1)]);
    }
    for i in 1..rings - 1 {
        for j in 0..seg {
            let (a, b, c, d) = (v(i, j), v(i + 1, j), v(i + 1, j + 1), v(i, j + 1));
            mesh.tri.push([a, b, c]);
            mesh.tri.push([a, c, d]);
        }
    }
    for j in 0..seg {
        mesh.tri.push([south, v(rings - 1, j + 1), v(rings - 1, j)]);
    }
    mesh
}

pub fn torus(major: f64, minor: f64, seg: usize, seg2: usize) -> Mesh {
    let (seg, seg2) = (seg.max(3), seg2.max(3));
    let mut mesh = Mesh::new();
    for i in 0..seg {
        let (s, c) = m::sincos_deg(360.0 * i as f64 / seg as f64);
        for j in 0..seg2 {
            let (sp, cp) = m::sincos_deg(360.0 * j as f64 / seg2 as f64);
            let rr = major + minor * cp;
            mesh.pos.push([rr * c, rr * s, minor * sp]);
        }
    }
    let v = |i: usize, j: usize| ((i % seg) * seg2 + (j % seg2)) as u32;
    for i in 0..seg {
        for j in 0..seg2 {
            let (a, b, c, d) = (v(i, j), v(i + 1, j), v(i + 1, j + 1), v(i, j + 1));
            mesh.tri.push([a, b, c]);
            mesh.tri.push([a, c, d]);
        }
    }
    orient_outward(mesh)
}

/// Extrude a simple polygon (in the xy plane) from z = 0 to z = h.
pub fn extrude(profile: &[P2], h: f64) -> Result<Mesh, String> {
    let mut p = poly2d::clean(profile);
    if p.len() < 3 {
        return Err("profile needs at least 3 points".into());
    }
    if poly2d::signed_area(&p) < 0.0 {
        p.reverse();
    }
    if !poly2d::is_simple(&p) {
        return Err("profile polygon intersects itself".into());
    }
    if h <= 0.0 {
        return Err("extrude height must be positive".into());
    }
    let caps = poly2d::triangulate(&p)?;
    let n = p.len() as u32;
    let mut mesh = Mesh::new();
    for q in &p {
        mesh.pos.push([q[0], q[1], 0.0]);
    }
    for q in &p {
        mesh.pos.push([q[0], q[1], h]);
    }
    for t in &caps {
        mesh.tri.push([t[0], t[2], t[1]]);
        mesh.tri.push([t[0] + n, t[1] + n, t[2] + n]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.tri.push([i, j, j + n]);
        mesh.tri.push([i, j + n, i + n]);
    }
    Ok(mesh)
}

/// Revolve a simple profile given as (radius, z) points around the z axis.
/// `angle` in degrees (360 for a closed solid of revolution).
pub fn revolve(profile: &[P2], angle: f64, seg: usize) -> Result<Mesh, String> {
    let mut p = poly2d::clean(profile);
    if p.len() < 3 {
        return Err("profile needs at least 3 points".into());
    }
    if p.iter().any(|q| q[0] < 0.0) {
        return Err("revolve profile must have radius (x) >= 0".into());
    }
    if poly2d::signed_area(&p) < 0.0 {
        p.reverse();
    }
    if !poly2d::is_simple(&p) {
        return Err("profile polygon intersects itself".into());
    }
    let full = angle >= 360.0;
    if angle.is_nan() || angle <= 0.0 {
        return Err("revolve angle must be positive".into());
    }
    let seg = seg.max(3);
    let steps = if full { seg } else { ((seg as f64 * angle / 360.0).ceil() as usize).max(1) };
    let nring = if full { steps } else { steps + 1 };
    let mut mesh = Mesh::new();
    // Vertex ids per profile point per ring.
    let mut ids: Vec<Vec<u32>> = Vec::new();
    for q in &p {
        if q[0] == 0.0 {
            mesh.pos.push([0.0, 0.0, q[1]]);
            ids.push(vec![mesh.pos.len() as u32 - 1; nring]);
        } else {
            let mut v = Vec::with_capacity(nring);
            for k in 0..nring {
                let a = angle.min(360.0) * k as f64 / steps as f64;
                let (s, c) = m::sincos_deg(a);
                mesh.pos.push([q[0] * c, q[0] * s, q[1]]);
                v.push(mesh.pos.len() as u32 - 1);
            }
            ids.push(v);
        }
    }
    let np = p.len();
    for i in 0..np {
        let j = (i + 1) % np;
        for k in 0..steps {
            let k1 = if full { (k + 1) % steps } else { k + 1 };
            let (a, b, c, d) = (ids[i][k], ids[j][k], ids[j][k1], ids[i][k1]);
            if a != b && b != c && a != c {
                mesh.tri.push([a, b, c]);
            }
            if a != c && c != d && a != d {
                mesh.tri.push([a, c, d]);
            }
        }
    }
    if !full {
        let caps = poly2d::triangulate(&p)?;
        for t in &caps {
            mesh.tri.push([ids[t[0] as usize][0], ids[t[2] as usize][0], ids[t[1] as usize][0]]);
            let l = nring - 1;
            mesh.tri.push([ids[t[0] as usize][l], ids[t[1] as usize][l], ids[t[2] as usize][l]]);
        }
    }
    mesh.compact();
    Ok(orient_outward(mesh))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn primitives_are_solid() {
        for m in [
            cuboid(1.0, 2.0, 3.0),
            cylinder(1.0, 2.0, 16),
            cone(1.0, 0.0, 2.0, 16),
            cone(0.0, 1.0, 2.0, 16),
            cone(2.0, 1.0, 2.0, 7),
            sphere(1.0, 16),
            sphere(1.0, 5),
            torus(3.0, 1.0, 12, 8),
            extrude(&[[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]], 1.0).unwrap(),
            revolve(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 2.0]], 360.0, 12).unwrap(),
            revolve(&[[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]], 360.0, 12).unwrap(),
            revolve(&[[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]], 90.0, 12).unwrap(),
            revolve(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 2.0]], 180.0, 12).unwrap(),
        ] {
            let r = m.report();
            assert!(r.is_solid(), "{:?}", r);
            assert!(m.volume() > 0.0);
        }
        assert!((cuboid(1.0, 2.0, 3.0).volume() - 6.0).abs() < 1e-12);
    }
}
