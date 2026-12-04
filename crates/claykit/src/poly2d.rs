//! 2D polygon helpers: signed area, exact-predicate ear clipping, offsets.

pub type P2 = [f64; 2];

pub fn signed_area(p: &[P2]) -> f64 {
    let n = p.len();
    let mut a = 0.0;
    for i in 0..n {
        let (x0, y0) = (p[i][0], p[i][1]);
        let (x1, y1) = (p[(i + 1) % n][0], p[(i + 1) % n][1]);
        a += x0 * y1 - x1 * y0;
    }
    a * 0.5
}

/// Remove consecutive duplicates (and a closing duplicate).
pub fn clean(p: &[P2]) -> Vec<P2> {
    let mut out: Vec<P2> = Vec::with_capacity(p.len());
    for q in p {
        if out.last() != Some(q) {
            out.push(*q);
        }
    }
    while out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// Drop vertices that lie within `tol` of the segment joining their
/// neighbours (near-duplicate points and almost straight joints). Keeps at
/// least three vertices.
pub fn simplify(p: &[P2], tol: f64) -> Vec<P2> {
    let mut out = clean(p);
    loop {
        let n = out.len();
        if n <= 3 {
            return out;
        }
        let mut best = (f64::INFINITY, usize::MAX);
        for i in 0..n {
            let (a, b, c) = (out[(i + n - 1) % n], out[i], out[(i + 1) % n]);
            let d = seg_dist(b, a, c);
            if d < best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            return out;
        }
        out.remove(best.1);
    }
}

fn seg_dist(p: P2, a: P2, b: P2) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 > 0.0 { (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = [a[0] + ab[0] * t - p[0], a[1] + ab[1] * t - p[1]];
    crate::math::m::sqrt(q[0] * q[0] + q[1] * q[1])
}

fn snap(p: &[P2]) -> Vec<[i64; 2]> {
    let mut m: f64 = 0.0;
    for q in p {
        m = m.max(q[0].abs()).max(q[1].abs());
    }
    let s = if m > 0.0 { (1u64 << 40) as f64 / m } else { 1.0 };
    p.iter().map(|q| [crate::math::m::round(q[0] * s) as i64, crate::math::m::round(q[1] * s) as i64]).collect()
}

fn o2(a: [i64; 2], b: [i64; 2], c: [i64; 2]) -> i32 {
    let v = (b[0] - a[0]) as i128 * (c[1] - a[1]) as i128 - (b[1] - a[1]) as i128 * (c[0] - a[0]) as i128;
    v.signum() as i32
}

/// Check that a polygon is simple (no two non-adjacent edges touch).
pub fn is_simple(p: &[P2]) -> bool {
    let q = snap(p);
    let n = q.len();
    if n < 3 {
        return false;
    }
    let inter = |a: [i64; 2], b: [i64; 2], c: [i64; 2], d: [i64; 2]| -> bool {
        let (o1, o2_, o3, o4) = (o2(a, b, c), o2(a, b, d), o2(c, d, a), o2(c, d, b));
        if o1 * o2_ < 0 && o3 * o4 < 0 {
            return true;
        }
        let on = |p: [i64; 2], q: [i64; 2], r: [i64; 2]| {
            o2(p, q, r) == 0 && r[0] >= p[0].min(q[0]) && r[0] <= p[0].max(q[0]) && r[1] >= p[1].min(q[1]) && r[1] <= p[1].max(q[1])
        };
        on(a, b, c) || on(a, b, d) || on(c, d, a) || on(c, d, b)
    };
    for i in 0..n {
        for j in i + 1..n {
            if j == i + 1 || (i == 0 && j == n - 1) {
                continue;
            }
            if inter(q[i], q[(i + 1) % n], q[j], q[(j + 1) % n]) {
                return false;
            }
        }
    }
    true
}

/// Ear-clip a simple counter-clockwise polygon. Returns index triples.
pub fn triangulate(p: &[P2]) -> Result<Vec<[u32; 3]>, String> {
    let q = snap(p);
    let mut idx: Vec<u32> = (0..q.len() as u32).collect();
    let mut out = Vec::new();
    // Drop exactly collinear vertices only if they would make degenerate ears; keep them otherwise.
    let mut guard = 0;
    while idx.len() > 3 {
        guard += 1;
        if guard > 100_000 {
            return Err("polygon triangulation did not terminate".into());
        }
        let n = idx.len();
        let mut found = None;
        for k in 0..n {
            let (a, b, c) = (idx[(k + n - 1) % n], idx[k], idx[(k + 1) % n]);
            let (pa, pb, pc) = (q[a as usize], q[b as usize], q[c as usize]);
            if o2(pa, pb, pc) <= 0 {
                continue;
            }
            let ok = idx.iter().all(|&v| {
                if v == a || v == b || v == c {
                    return true;
                }
                let pv = q[v as usize];
                if pv == pa || pv == pb || pv == pc {
                    return true;
                }
                !(o2(pa, pb, pv) >= 0 && o2(pb, pc, pv) >= 0 && o2(pc, pa, pv) >= 0)
            });
            if ok {
                found = Some((k, a, b, c));
                break;
            }
        }
        match found {
            Some((k, a, b, c)) => {
                out.push([a, b, c]);
                idx.remove(k);
            }
            None => {
                // Remove a collinear vertex if any (zero-area spike), else fail.
                let n = idx.len();
                let pos = (0..n).find(|&k| {
                    let (a, b, c) = (idx[(k + n - 1) % n], idx[k], idx[(k + 1) % n]);
                    o2(q[a as usize], q[b as usize], q[c as usize]) == 0
                });
                match pos {
                    Some(k) => {
                        idx.remove(k);
                    }
                    None => return Err("polygon is not simple".into()),
                }
            }
        }
    }
    if idx.len() == 3 && o2(q[idx[0] as usize], q[idx[1] as usize], q[idx[2] as usize]) > 0 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    Ok(out)
}

/// Mitred offset of a CCW polygon (positive = outward).
pub fn offset(p: &[P2], d: f64) -> Vec<P2> {
    let n = p.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let a = p[(i + n - 1) % n];
        let b = p[i];
        let c = p[(i + 1) % n];
        let n1 = edge_normal(a, b);
        let n2 = edge_normal(b, c);
        let m = [n1[0] + n2[0], n1[1] + n2[1]];
        let ml = m[0] * m[0] + m[1] * m[1];
        let k = if ml > 1e-24 { 2.0 * d / ml } else { d };
        out.push([b[0] + m[0] * k, b[1] + m[1] * k]);
    }
    out
}

/// Outward unit normal of edge a->b for a CCW polygon.
pub fn edge_normal(a: P2, b: P2) -> P2 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = crate::math::m::hypot(dx, dy);
    if l == 0.0 {
        [0.0, 0.0]
    } else {
        [dy / l, -dx / l]
    }
}

/// Regular polygon approximating a circle (CCW, first vertex on +x).
pub fn circle(r: f64, seg: usize) -> Vec<P2> {
    (0..seg)
        .map(|i| {
            let (s, c) = crate::math::m::sincos_deg(360.0 * i as f64 / seg as f64);
            [r * c, r * s]
        })
        .collect()
}
