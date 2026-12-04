//! Exact self-intersection detection for triangle meshes.

use crate::boolean::grid_quantum;
use crate::bvh::Bvh;
use crate::exact::{orient2d_i, orient3d};
use crate::mesh::Mesh;

type P = [i64; 3];

fn axes(a: &P, b: &P, c: &P) -> (usize, usize) {
    let n = crate::exact::normal_i(a, b, c);
    let k = if n[0].abs() >= n[1].abs() && n[0].abs() >= n[2].abs() {
        0
    } else if n[1].abs() >= n[2].abs() {
        1
    } else {
        2
    };
    ((k + 1) % 3, (k + 2) % 3)
}

fn on_seg2(p: &P, q: &P, r: &P, i: usize, j: usize) -> bool {
    orient2d_i(p, q, r, i, j) == 0 && r[i] >= p[i].min(q[i]) && r[i] <= p[i].max(q[i]) && r[j] >= p[j].min(q[j]) && r[j] <= p[j].max(q[j])
}

fn seg_seg2(p: &P, q: &P, r: &P, s: &P, i: usize, j: usize) -> bool {
    let (o1, o2) = (orient2d_i(p, q, r, i, j), orient2d_i(p, q, s, i, j));
    let (o3, o4) = (orient2d_i(r, s, p, i, j), orient2d_i(r, s, q, i, j));
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    on_seg2(p, q, r, i, j) || on_seg2(p, q, s, i, j) || on_seg2(r, s, p, i, j) || on_seg2(r, s, q, i, j)
}

fn in_tri2(p: &P, a: &P, b: &P, c: &P, i: usize, j: usize) -> bool {
    let s = orient2d_i(a, b, c, i, j);
    s != 0 && s * orient2d_i(a, b, p, i, j) >= 0 && s * orient2d_i(b, c, p, i, j) >= 0 && s * orient2d_i(c, a, p, i, j) >= 0
}

/// Does the closed segment pq meet the closed triangle abc?
pub fn seg_tri(p: &P, q: &P, a: &P, b: &P, c: &P) -> bool {
    let s1 = orient3d(a, b, c, p);
    let s2 = orient3d(a, b, c, q);
    if s1 * s2 > 0 {
        return false;
    }
    if s1 == 0 && s2 == 0 {
        let (i, j) = axes(a, b, c);
        return in_tri2(p, a, b, c, i, j)
            || in_tri2(q, a, b, c, i, j)
            || seg_seg2(p, q, a, b, i, j)
            || seg_seg2(p, q, b, c, i, j)
            || seg_seg2(p, q, c, a, i, j);
    }
    let e1 = orient3d(p, q, a, b);
    let e2 = orient3d(p, q, b, c);
    let e3 = orient3d(p, q, c, a);
    (e1 >= 0 && e2 >= 0 && e3 >= 0) || (e1 <= 0 && e2 <= 0 && e3 <= 0)
}

/// Is direction (a - v) inside the closed wedge of coplanar triangle (v, c, d) at v?
fn in_wedge(v: &P, a: &P, c: &P, d: &P) -> bool {
    if orient3d(v, c, d, a) != 0 {
        return false;
    }
    let (i, j) = axes(v, c, d);
    let s = orient2d_i(v, c, d, i, j);
    if s == 0 {
        return false;
    }
    s * orient2d_i(v, c, a, i, j) >= 0 && s * orient2d_i(v, a, d, i, j) >= 0
}

/// Do two triangles intersect anywhere other than in their shared vertices/edge?
pub fn tris_clash(t1: [u32; 3], mut t2: [u32; 3], v: &[P]) -> bool {
    // Vertices at the same position count as shared (pinch points are allowed).
    for x in t2.iter_mut() {
        if let Some(&y) = t1.iter().find(|&&y| v[y as usize] == v[*x as usize]) {
            *x = y;
        }
    }
    let p = |i: u32| &v[i as usize];
    let degenerate = |t: &[u32; 3]| p(t[0]) == p(t[1]) || p(t[1]) == p(t[2]) || p(t[0]) == p(t[2]);
    if degenerate(&t1) || degenerate(&t2) {
        // Zero-length edges are reported by mesh validation, not here.
        return false;
    }
    let shared: Vec<u32> = t1.iter().copied().filter(|x| t2.contains(x)).collect();
    match shared.len() {
        0 => {
            for k in 0..3 {
                if seg_tri(p(t1[k]), p(t1[(k + 1) % 3]), p(t2[0]), p(t2[1]), p(t2[2])) {
                    return true;
                }
                if seg_tri(p(t2[k]), p(t2[(k + 1) % 3]), p(t1[0]), p(t1[1]), p(t1[2])) {
                    return true;
                }
            }
            false
        }
        1 => {
            let s = shared[0];
            let rot = |t: [u32; 3]| {
                let i = t.iter().position(|&x| x == s).unwrap();
                (t[(i + 1) % 3], t[(i + 2) % 3])
            };
            let (a, b) = rot(t1);
            let (c, d) = rot(t2);
            seg_tri(p(a), p(b), p(s), p(c), p(d))
                || seg_tri(p(c), p(d), p(s), p(a), p(b))
                || in_wedge(p(s), p(a), p(c), p(d))
                || in_wedge(p(s), p(b), p(c), p(d))
                || in_wedge(p(s), p(c), p(a), p(b))
                || in_wedge(p(s), p(d), p(a), p(b))
        }
        2 => {
            let a = t1.iter().copied().find(|x| !shared.contains(x)).unwrap();
            let b = t2.iter().copied().find(|x| !shared.contains(x)).unwrap();
            let (u, w) = (shared[0], shared[1]);
            if orient3d(p(u), p(w), p(a), p(b)) != 0 {
                return false;
            }
            let (i, j) = axes(p(u), p(w), p(a));
            orient2d_i(p(u), p(w), p(a), i, j) * orient2d_i(p(u), p(w), p(b), i, j) > 0
        }
        _ => true,
    }
}

/// Count pairs of triangles that intersect improperly (after snapping the mesh
/// to the exact grid). Stops counting at `limit`.
pub fn self_intersections(m: &Mesh, limit: usize) -> usize {
    if m.tri.is_empty() {
        return 0;
    }
    let q = grid_quantum(&[m]);
    clashes(m, q, None, limit)
}

/// Like `self_intersections` on grid step `q`, but only pairs involving at least
/// one triangle flagged in `only` are tested.
pub fn clashes(m: &Mesh, q: f64, only: Option<&[bool]>, limit: usize) -> usize {
    let v: Vec<P> = m.pos.iter().map(|p| p.map(|c| if c.is_finite() { crate::math::m::round(c / q) as i64 } else { 0 })).collect();
    clash_pairs(&v, &m.tri, only, limit).len()
}

/// Pairs of triangles (on integer coordinates) that intersect improperly.
/// With `only`, pairs where neither triangle is flagged are skipped.
pub fn clash_pairs(v: &[P], tri: &[[u32; 3]], only: Option<&[bool]>, limit: usize) -> Vec<(u32, u32)> {
    let boxes: Vec<(P, P)> = tri
        .iter()
        .map(|t| {
            let mut lo = v[t[0] as usize];
            let mut hi = lo;
            for &i in &t[1..] {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[i as usize][k]);
                    hi[k] = hi[k].max(v[i as usize][k]);
                }
            }
            (lo, hi)
        })
        .collect();
    let flag = |i: usize| only.is_none_or(|o| o[i]);
    let mut out = Vec::new();
    if !(0..tri.len()).any(flag) {
        return out;
    }
    let bvh = Bvh::build(&boxes);
    let mut cand = Vec::new();
    for (i, t) in tri.iter().enumerate() {
        if !flag(i) {
            continue;
        }
        cand.clear();
        bvh.query(&boxes[i].0, &boxes[i].1, &mut cand);
        cand.sort_unstable();
        for &j in &cand {
            let j = j as usize;
            // Flagged pairs are visited twice: keep the one with i < j.
            if j == i || (flag(j) && j < i) {
                continue;
            }
            if tris_clash(*t, tri[j], v) {
                out.push((i.min(j) as u32, i.max(j) as u32));
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}
