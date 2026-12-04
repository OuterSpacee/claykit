//! Exact mesh booleans (union, intersection, difference).
//!
//! Method, in short:
//! 1. Both operands are snapped to a shared power-of-two integer grid.
//! 2. Every pair of triangles whose boxes overlap is intersected with exact
//!    integer predicates. Intersection points are exact rationals with a
//!    canonical symbolic key (vertex / edge x face / edge x edge), so the same
//!    point found from different triangle pairs is always the same point.
//!    Coplanar overlaps are handled exactly in 2D.
//! 3. Each cut triangle is re-triangulated with the intersection segments as
//!    constraints (exact orientation tests on rational points).
//! 4. Fragments are grouped into patches bounded by intersection curves. Each
//!    patch is classified inside/outside/on the other operand by an exact local
//!    test at a curve, or by an exact ray parity test when it touches no curve.
//! 5. Kept fragments are assembled, rounded back to the grid, cleaned of
//!    zero-area triangles and validated.

use crate::bvh::Bvh;
use crate::cdt;
use crate::cleanup;
use crate::exact::*;
use crate::math::{Bbox, V3};
use crate::mesh::Mesh;
use crate::simplify;
use crate::util::{ekey, map, map_cap, FxHashMap, FxHashSet};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    Union,
    Intersection,
    Difference,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoolError {
    pub msg: String,
    /// Which operand (0 = first, 1 = second) the problem is attributed to, if known.
    pub operand: Option<usize>,
}

impl std::fmt::Display for BoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}

fn err(msg: impl Into<String>, operand: Option<usize>) -> BoolError {
    BoolError { msg: msg.into(), operand }
}

/// Bits of the integer grid used for snapping (|coordinate| <= 2^GRID_BITS).
pub const GRID_BITS: i32 = 24;

/// Power-of-two grid step for a set of meshes.
pub fn grid_quantum(meshes: &[&Mesh]) -> f64 {
    let mut m: f64 = 0.0;
    for me in meshes {
        for t in &me.tri {
            for &i in t {
                for c in me.pos[i as usize] {
                    m = m.max(c.abs());
                }
            }
        }
    }
    if m == 0.0 || !m.is_finite() {
        m = 1.0;
    }
    // Smallest e with m <= 2^(e + GRID_BITS).
    let mut e = crate::math::m::ceil(crate::math::m::ln(m) / core::f64::consts::LN_2) as i32 - GRID_BITS;
    while 2f64.powi(e + GRID_BITS) < m {
        e += 1;
    }
    while e > -1060 && 2f64.powi(e - 1 + GRID_BITS) >= m {
        e -= 1;
    }
    2f64.powi(e)
}

/// Prepared operand on the integer grid.
struct Solid {
    v: Vec<[i64; 3]>,
    t: Vec<[u32; 3]>,
    nrm: Vec<[i128; 3]>,
    tedge: Vec<[u32; 3]>,
    etris: Vec<[u32; 2]>,
    bb: Vec<([i64; 3], [i64; 3])>,
    bvh: Bvh<i64>,
    lo: [i64; 3],
    hi: [i64; 3],
}

fn snap_mesh(m: &Mesh, q: f64, which: usize) -> Result<Solid, BoolError> {
    let inv = 1.0 / q;
    // Weld bit-identical positions, then round each vertex to the grid.
    let mut idx: FxHashMap<[u64; 3], u32> = map_cap(m.pos.len());
    let mut v: Vec<[i64; 3]> = Vec::with_capacity(m.pos.len());
    let mut remap = Vec::with_capacity(m.pos.len());
    for p in &m.pos {
        if !p.iter().all(|c| c.is_finite()) {
            remap.push(u32::MAX);
            continue;
        }
        let key = p.map(|c| if c == 0.0 { 0u64 } else { c.to_bits() });
        let id = *idx.entry(key).or_insert_with(|| {
            v.push([crate::math::m::round(p[0] * inv) as i64, crate::math::m::round(p[1] * inv) as i64, crate::math::m::round(p[2] * inv) as i64]);
            (v.len() - 1) as u32
        });
        remap.push(id);
    }
    let mut t = Vec::with_capacity(m.tri.len());
    let mut srcn = Vec::with_capacity(m.tri.len());
    for tr in &m.tri {
        let r = [remap[tr[0] as usize], remap[tr[1] as usize], remap[tr[2] as usize]];
        if r.contains(&u32::MAX) {
            return Err(err("operand has non-finite coordinates", Some(which)));
        }
        if r[0] == r[1] || r[1] == r[2] || r[0] == r[2] {
            continue;
        }
        t.push(r);
        srcn.push(crate::math::cross(
            crate::math::sub(m.pos[tr[1] as usize], m.pos[tr[0] as usize]),
            crate::math::sub(m.pos[tr[2] as usize], m.pos[tr[0] as usize]),
        ));
    }
    // Snapping can flatten or invert tiny triangles, or put two vertices on
    // one grid point: repair locally.
    let mut exact = vec![[0.0; 3]; v.len()];
    for (p, &id) in m.pos.iter().zip(&remap) {
        if id != u32::MAX {
            exact[id as usize] = [p[0] * inv, p[1] * inv, p[2] * inv];
        }
    }
    simplify::collapse_short(&mut v, &exact, &mut t, &mut srcn, 1.5);
    simplify::repair(&v, &mut t, &mut srcn);
    simplify::nudge_duplicates(&mut v, &t, &srcn);
    remove_flat_pairs(&mut t);
    cleanup::fix_degenerate(&v, &mut t);
    remove_flat_pairs(&mut t);
    let mut s = Solid { v, t, nrm: Vec::new(), tedge: Vec::new(), etris: Vec::new(), bb: Vec::new(), bvh: Bvh::default(), lo: [0; 3], hi: [0; 3] };
    // Validate topology.
    let mut groups: FxHashMap<(u32, u32), (u32, u32, u32)> = map_cap(s.t.len() * 2);
    for (i, tr) in s.t.iter().enumerate() {
        for j in 0..3 {
            let (a, b) = (tr[j], tr[(j + 1) % 3]);
            let e = groups.entry(ekey(a, b)).or_insert((0, 0, u32::MAX));
            if a < b {
                e.0 += 1
            } else {
                e.1 += 1
            }
            let _ = i;
        }
    }
    let mut bad = 0;
    for &(f, b, _) in groups.values() {
        if f != 1 || b != 1 {
            bad += 1;
        }
    }
    if bad > 0 {
        return Err(err(format!("operand is not a closed, consistently oriented 2-manifold ({} bad edges after snapping to the grid)", bad), Some(which)));
    }
    for tr in &s.t {
        let n = normal_i(&s.v[tr[0] as usize], &s.v[tr[1] as usize], &s.v[tr[2] as usize]);
        if n == [0, 0, 0] {
            return Err(err("operand has zero-area triangles that could not be repaired", Some(which)));
        }
        s.nrm.push(n);
    }
    // Edges.
    let mut emap: FxHashMap<(u32, u32), u32> = map_cap(s.t.len() * 2);
    for tr in &s.t {
        let mut te = [0u32; 3];
        for j in 0..3 {
            let k = ekey(tr[j], tr[(j + 1) % 3]);
            let n = emap.len() as u32;
            let id = *emap.entry(k).or_insert(n);
            if id == n {
                s.etris.push([u32::MAX; 2]);
            }
            te[j] = id;
        }
        s.tedge.push(te);
    }
    for (i, te) in s.tedge.iter().enumerate() {
        for &e in te {
            let slot = &mut s.etris[e as usize];
            if slot[0] == u32::MAX {
                slot[0] = i as u32;
            } else {
                slot[1] = i as u32;
            }
        }
    }
    s.lo = [i64::MAX; 3];
    s.hi = [i64::MIN; 3];
    for tr in &s.t {
        let mut lo = [i64::MAX; 3];
        let mut hi = [i64::MIN; 3];
        for &i in tr {
            for k in 0..3 {
                lo[k] = lo[k].min(s.v[i as usize][k]);
                hi[k] = hi[k].max(s.v[i as usize][k]);
            }
        }
        for k in 0..3 {
            s.lo[k] = s.lo[k].min(lo[k]);
            s.hi[k] = s.hi[k].max(hi[k]);
        }
        s.bb.push((lo, hi));
    }
    s.bvh = Bvh::build(&s.bb);
    Ok(s)
}

/// Remove pairs of triangles that are mirror images of each other
/// (zero-volume flaps that can appear after snapping).
fn remove_flat_pairs(t: &mut Vec<[u32; 3]>) {
    let mut seen: FxHashMap<[u32; 3], usize> = map_cap(t.len());
    let canon = |r: &[u32; 3]| {
        let mut s = *r;
        s.sort_unstable();
        s
    };
    let mut kill = vec![false; t.len()];
    for (i, r) in t.iter().enumerate() {
        let c = canon(r);
        if let Some(&j) = seen.get(&c) {
            if !kill[j] {
                kill[i] = true;
                kill[j] = true;
                seen.remove(&c);
                continue;
            }
        }
        seen.insert(c, i);
    }
    let mut k = 0;
    t.retain(|_| {
        k += 1;
        !kill[k - 1]
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Key {
    V([i64; 3]),
    /// Edge of mesh `m` crossing the interior of a triangle of the other mesh.
    EF(u8, u32, u32),
    /// Edge of mesh 0 crossing edge of mesh 1.
    EE(u32, u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Feat {
    Vert(usize),
    Edge(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Loc {
    Corner,
    OnEdge(usize),
    Interior,
}

#[derive(Default, Clone)]
struct TriReg {
    interior: Vec<u32>,
    cons: Vec<(u32, u32, u32)>,
    copl: Vec<u32>,
}

/// Context id of a constraint: other triangle * 2 + coplanar flag.
#[inline]
fn ctx_id(other: u32, coplanar: bool) -> u32 {
    other * 2 + coplanar as u32
}

struct Ctx {
    s: [Solid; 2],
    pts: Vec<HP>,
    keys: FxHashMap<Key, u32>,
    vpid: [Vec<u32>; 2],
    edge_pts: [FxHashMap<u32, Vec<u32>>; 2],
    reg: [FxHashMap<u32, TriReg>; 2],
}

impl Ctx {
    fn pid(&mut self, k: Key, hp: impl FnOnce() -> HP) -> u32 {
        if let Some(&id) = self.keys.get(&k) {
            return id;
        }
        let id = self.pts.len() as u32;
        self.pts.push(hp());
        self.keys.insert(k, id);
        id
    }
    fn vpid(&mut self, m: usize, vi: u32) -> u32 {
        let cur = self.vpid[m][vi as usize];
        if cur != u32::MAX {
            return cur;
        }
        let c = self.s[m].v[vi as usize];
        let id = self.pid(Key::V(c), || HP::explicit(c));
        self.vpid[m][vi as usize] = id;
        id
    }
    fn corners(&self, m: usize, t: u32) -> [[i64; 3]; 3] {
        let tr = self.s[m].t[t as usize];
        [self.s[m].v[tr[0] as usize], self.s[m].v[tr[1] as usize], self.s[m].v[tr[2] as usize]]
    }
    fn reg_point(&mut self, m: usize, t: u32, loc: Loc, pid: u32) {
        match loc {
            Loc::Corner => {}
            Loc::OnEdge(j) => {
                let e = self.s[m].tedge[t as usize][j];
                self.edge_pts[m].entry(e).or_default().push(pid);
            }
            Loc::Interior => self.reg[m].entry(t).or_default().interior.push(pid),
        }
    }
    fn reg_seg(&mut self, m: usize, t: u32, a: u32, b: u32, ctx: u32) {
        self.reg[m].entry(t).or_default().cons.push((a, b, ctx));
    }
}

/// Features of triangle (corners c, signs s against the other plane):
/// returns the features and, when an edge lies in the plane, its index.
fn plane_features(s: [i32; 3]) -> (Vec<Feat>, Option<usize>) {
    let zeros: Vec<usize> = (0..3).filter(|&i| s[i] == 0).collect();
    let mut f = Vec::new();
    match zeros.len() {
        0 => {
            for j in 0..3 {
                if s[j] * s[(j + 1) % 3] < 0 {
                    f.push(Feat::Edge(j));
                }
            }
            (f, None)
        }
        1 => {
            let i = zeros[0];
            f.push(Feat::Vert(i));
            let (a, b) = ((i + 1) % 3, (i + 2) % 3);
            if s[a] * s[b] < 0 {
                f.push(Feat::Edge(a));
            }
            (f, None)
        }
        2 => {
            let (i, j) = (zeros[0], zeros[1]);
            f.push(Feat::Vert(i));
            f.push(Feat::Vert(j));
            let e = if (i + 1) % 3 == j { i } else { j };
            (f, Some(e))
        }
        _ => (f, None),
    }
}

fn feat_point(f: Feat, c: &[[i64; 3]; 3], o: &[[i64; 3]; 3]) -> HP {
    match f {
        Feat::Vert(i) => HP::explicit(c[i]),
        Feat::Edge(j) => lpi(&c[j], &c[(j + 1) % 3], &o[0], &o[1], &o[2]),
    }
}

fn cross_i(a: &[i128; 3], b: &[i128; 3]) -> [i128; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn process_pair(cx: &mut Ctx, t0: u32, t1: u32) {
    let a = cx.corners(0, t0);
    let b = cx.corners(1, t1);
    let sa = [orient3d(&b[0], &b[1], &b[2], &a[0]), orient3d(&b[0], &b[1], &b[2], &a[1]), orient3d(&b[0], &b[1], &b[2], &a[2])];
    if (sa[0] > 0 && sa[1] > 0 && sa[2] > 0) || (sa[0] < 0 && sa[1] < 0 && sa[2] < 0) {
        return;
    }
    let sb = [orient3d(&a[0], &a[1], &a[2], &b[0]), orient3d(&a[0], &a[1], &a[2], &b[1]), orient3d(&a[0], &a[1], &a[2], &b[2])];
    if (sb[0] > 0 && sb[1] > 0 && sb[2] > 0) || (sb[0] < 0 && sb[1] < 0 && sb[2] < 0) {
        return;
    }
    if sb == [0, 0, 0] {
        coplanar_pair(cx, t0, t1, &a, &b);
        return;
    }
    let (fa, ea_plane) = plane_features(sa);
    let (fb, eb_plane) = plane_features(sb);
    if fa.is_empty() || fb.is_empty() {
        return;
    }
    let d = cross_i(&cx.s[0].nrm[t0 as usize], &cx.s[1].nrm[t1 as usize]);
    let mut pa: Vec<(Feat, HP)> = fa.iter().map(|&f| (f, feat_point(f, &a, &b))).collect();
    let mut pb: Vec<(Feat, HP)> = fb.iter().map(|&f| (f, feat_point(f, &b, &a))).collect();
    for p in [&mut pa, &mut pb] {
        if p.len() == 2 {
            match cmp_dir(&p[0].1, &p[1].1, &d) {
                Ordering::Greater => p.swap(0, 1),
                Ordering::Equal => {
                    p.pop();
                }
                _ => {}
            }
        }
    }
    let (alo, ahi) = (pa[0], *pa.last().unwrap());
    let (blo, bhi) = (pb[0], *pb.last().unwrap());
    // Start = max(alo, blo); end = min(ahi, bhi). Side 0 = A, 1 = B.
    let start = if cmp_dir(&alo.1, &blo.1, &d) != Ordering::Less { (0usize, alo) } else { (1usize, blo) };
    let end = if cmp_dir(&ahi.1, &bhi.1, &d) != Ordering::Greater { (0usize, ahi) } else { (1usize, bhi) };
    let c = cmp_dir(&start.1 .1, &end.1 .1, &d);
    if c == Ordering::Greater {
        return;
    }
    let te0 = cx.s[0].tedge[t0 as usize];
    let te1 = cx.s[1].tedge[t1 as usize];
    // Resolve an endpoint into (key, point, location in t0, location in t1).
    let resolve = |side: usize, f: Feat, hp: HP| -> (Key, HP, Loc, Loc) {
        let other = if side == 0 { &pb } else { &pa };
        let mate = other.iter().find(|(_, q)| same_point(&hp, q)).map(|x| x.0);
        let (fa_, fb_) = if side == 0 { (Some(f), mate) } else { (mate, Some(f)) };
        match (fa_, fb_) {
            (Some(Feat::Vert(i)), fbm) => {
                let l1 = match fbm {
                    Some(Feat::Vert(_)) => Loc::Corner,
                    Some(Feat::Edge(j)) => Loc::OnEdge(j),
                    None => eb_plane.map_or(Loc::Interior, Loc::OnEdge),
                };
                (Key::V(a[i]), HP::explicit(a[i]), Loc::Corner, l1)
            }
            (fam, Some(Feat::Vert(j))) => {
                let l0 = match fam {
                    Some(Feat::Edge(i)) => Loc::OnEdge(i),
                    _ => ea_plane.map_or(Loc::Interior, Loc::OnEdge),
                };
                (Key::V(b[j]), HP::explicit(b[j]), l0, Loc::Corner)
            }
            (Some(Feat::Edge(i)), Some(Feat::Edge(j))) => (Key::EE(te0[i], te1[j]), hp, Loc::OnEdge(i), Loc::OnEdge(j)),
            (Some(Feat::Edge(i)), None) => match eb_plane {
                Some(j) => (Key::EE(te0[i], te1[j]), hp, Loc::OnEdge(i), Loc::OnEdge(j)),
                None => (Key::EF(0, te0[i], t1), hp, Loc::OnEdge(i), Loc::Interior),
            },
            (None, Some(Feat::Edge(j))) => match ea_plane {
                Some(i) => (Key::EE(te0[i], te1[j]), hp, Loc::OnEdge(i), Loc::OnEdge(j)),
                None => (Key::EF(1, te1[j], t0), hp, Loc::Interior, Loc::OnEdge(j)),
            },
            (None, None) => unreachable!(),
        }
    };
    let (k0, h0, l00, l01) = resolve(start.0, start.1 .0, start.1 .1);
    let p0 = cx.pid(k0, || h0);
    cx.reg_point(0, t0, l00, p0);
    cx.reg_point(1, t1, l01, p0);
    if c == Ordering::Equal {
        return;
    }
    let (k1, h1, l10, l11) = resolve(end.0, end.1 .0, end.1 .1);
    let p1 = cx.pid(k1, || h1);
    cx.reg_point(0, t0, l10, p1);
    cx.reg_point(1, t1, l11, p1);
    if p0 != p1 {
        cx.reg_seg(0, t0, p0, p1, ctx_id(t1, false));
        cx.reg_seg(1, t1, p0, p1, ctx_id(t0, false));
    }
}

fn proj_axes(n: &[i128; 3]) -> (usize, usize, usize) {
    let k = if n[0].abs() >= n[1].abs() && n[0].abs() >= n[2].abs() {
        0
    } else if n[1].abs() >= n[2].abs() {
        1
    } else {
        2
    };
    (k, (k + 1) % 3, (k + 2) % 3)
}

/// Location of p in triangle tri (2D on axes i, j); None if outside.
fn locate2(p: &[i64; 3], tri: &[[i64; 3]; 3], s: i32, i: usize, j: usize) -> Option<Loc> {
    let o: Vec<i32> = (0..3).map(|e| s * orient2d_i(&tri[e], &tri[(e + 1) % 3], p, i, j)).collect();
    if o.iter().any(|&x| x < 0) {
        return None;
    }
    let z: Vec<usize> = (0..3).filter(|&e| o[e] == 0).collect();
    match z.len() {
        0 => Some(Loc::Interior),
        1 => Some(Loc::OnEdge(z[0])),
        _ => Some(Loc::Corner),
    }
}

fn coplanar_pair(cx: &mut Ctx, t0: u32, t1: u32, a: &[[i64; 3]; 3], b: &[[i64; 3]; 3]) {
    let (k, i, j) = proj_axes(&cx.s[0].nrm[t0 as usize]);
    let sa = orient2d_i(&a[0], &a[1], &a[2], i, j);
    let sb = orient2d_i(&b[0], &b[1], &b[2], i, j);
    if sa == 0 || sb == 0 {
        return;
    }
    let te0 = cx.s[0].tedge[t0 as usize];
    let te1 = cx.s[1].tedge[t1 as usize];
    let loc_a: Vec<Option<Loc>> = (0..3).map(|x| locate2(&a[x], b, sb, i, j)).collect();
    let loc_b: Vec<Option<Loc>> = (0..3).map(|x| locate2(&b[x], a, sa, i, j)).collect();
    if loc_a.iter().all(|l| l.is_none()) && loc_b.iter().all(|l| l.is_none()) {
        // Possibly only edge crossings; checked below.
    }
    let mut va = [u32::MAX; 3];
    let mut vb = [u32::MAX; 3];
    for x in 0..3 {
        va[x] = cx.pid(Key::V(a[x]), || HP::explicit(a[x]));
        vb[x] = cx.pid(Key::V(b[x]), || HP::explicit(b[x]));
    }
    for x in 0..3 {
        if let Some(l) = loc_a[x] {
            cx.reg_point(1, t1, l, va[x]);
        }
        if let Some(l) = loc_b[x] {
            cx.reg_point(0, t0, l, vb[x]);
        }
    }
    // Proper edge crossings.
    let mut ee = [[u32::MAX; 3]; 3];
    let mut unit = [0i64; 3];
    unit[k] = 1;
    let mut any = loc_a.iter().any(|l| l.is_some()) || loc_b.iter().any(|l| l.is_some());
    for x in 0..3 {
        let (p, q) = (&a[x], &a[(x + 1) % 3]);
        for y in 0..3 {
            let (r, s) = (&b[y], &b[(y + 1) % 3]);
            let o1 = orient2d_i(p, q, r, i, j);
            let o2 = orient2d_i(p, q, s, i, j);
            let o3 = orient2d_i(r, s, p, i, j);
            let o4 = orient2d_i(r, s, q, i, j);
            if o1 * o2 < 0 && o3 * o4 < 0 {
                let third = [r[0] + unit[0], r[1] + unit[1], r[2] + unit[2]];
                let (pp, qq, rr, ss) = (*p, *q, *r, *s);
                let id = cx.pid(Key::EE(te0[x], te1[y]), || lpi(&pp, &qq, &rr, &ss, &third));
                ee[x][y] = id;
                cx.reg_point(0, t0, Loc::OnEdge(x), id);
                cx.reg_point(1, t1, Loc::OnEdge(y), id);
                any = true;
            }
        }
    }
    if !any {
        return;
    }
    cx.reg[0].entry(t0).or_default().copl.push(t1);
    cx.reg[1].entry(t1).or_default().copl.push(t0);
    // Constraints: edges of each triangle clipped to the other.
    for side in 0..2 {
        let (me, other, sother, loc_me_in_other, loc_other_in_me) = if side == 0 { (b, a, sa, &loc_b, &loc_a) } else { (a, b, sb, &loc_a, &loc_b) };
        let _ = sother;
        // `me` edges are clipped to `other`; constraints go to the `other` triangle.
        for y in 0..3 {
            let mut cand: Vec<u32> = Vec::new();
            if loc_me_in_other[y].is_some() {
                cand.push(if side == 0 { vb[y] } else { va[y] });
            }
            if loc_me_in_other[(y + 1) % 3].is_some() {
                cand.push(if side == 0 { vb[(y + 1) % 3] } else { va[(y + 1) % 3] });
            }
            for x in 0..3 {
                // Vertex of `other` lying on this edge of `me`.
                if loc_other_in_me[x] == Some(Loc::OnEdge(y)) {
                    cand.push(if side == 0 { va[x] } else { vb[x] });
                }
                let id = if side == 0 { ee[x][y] } else { ee[y][x] };
                if id != u32::MAX {
                    cand.push(id);
                }
            }
            cand.sort_unstable();
            cand.dedup();
            if cand.len() < 2 {
                continue;
            }
            let (p, q) = (me[y], me[(y + 1) % 3]);
            let ax = (0..3).max_by_key(|&c| (q[c] - p[c]).abs()).unwrap();
            let incr = q[ax] > p[ax];
            let pts = &cx.pts;
            cand.sort_by(|&u, &v| {
                let o = cmp_coord(&pts[u as usize], &pts[v as usize], ax);
                if incr {
                    o
                } else {
                    o.reverse()
                }
            });
            let (s0, s1) = (cand[0], *cand.last().unwrap());
            if s0 != s1 {
                let _ = other;
                if side == 0 {
                    cx.reg_seg(0, t0, s0, s1, ctx_id(t1, true));
                } else {
                    cx.reg_seg(1, t1, s0, s1, ctx_id(t0, true));
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Label {
    Unknown,
    In,
    Out,
    OnSame,
    OnOpp,
}

struct Frags {
    v: Vec<[u32; 3]>,
    src: Vec<u32>,
    /// Undirected piece -> contexts (other triangle * 2 + coplanar).
    piece: FxHashMap<(u32, u32), Vec<u32>>,
}

/// Exact ray parity: is integer point p inside solid s? None if p is on its surface
/// or every ray direction was degenerate.
fn point_inside(s: &Solid, p: &[i64; 3]) -> Option<bool> {
    const DIRS: [[i64; 3]; 8] = [
        [1 << 28, 3, 5],
        [7, 1 << 28, 11],
        [13, 17, 1 << 28],
        [-(1 << 28), 19, -23],
        [29, -(1 << 28), 31],
        [-37, 41, -(1 << 28)],
        [1 << 27, 1 << 26, 43],
        [47, -(1 << 27), 1 << 26],
    ];
    'dir: for d in DIRS {
        let f = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
        let lo = [p[0].min(f[0]), p[1].min(f[1]), p[2].min(f[2])];
        let hi = [p[0].max(f[0]), p[1].max(f[1]), p[2].max(f[2])];
        let mut cand = Vec::new();
        s.bvh.query(&lo, &hi, &mut cand);
        cand.sort_unstable();
        let mut count = 0;
        for &t in &cand {
            let tr = s.t[t as usize];
            let (a, b, c) = (&s.v[tr[0] as usize], &s.v[tr[1] as usize], &s.v[tr[2] as usize]);
            let s1 = orient3d(a, b, c, p);
            let s2 = orient3d(a, b, c, &f);
            if s1 == 0 {
                // p on the plane: inside the triangle means on the surface.
                let (_, i, j) = proj_axes(&s.nrm[t as usize]);
                let st = orient2d_i(a, b, c, i, j);
                if locate2(p, &[*a, *b, *c], st, i, j).is_some() {
                    return None;
                }
                continue;
            }
            if s2 == 0 {
                continue 'dir;
            }
            if s1 == s2 {
                continue;
            }
            let e1 = orient3d(p, &f, a, b);
            let e2 = orient3d(p, &f, b, c);
            let e3 = orient3d(p, &f, c, a);
            if e1 == 0 || e2 == 0 || e3 == 0 {
                // Ray hits an edge or vertex exactly: try another direction,
                // unless the triangle is clearly missed.
                if (e1 > 0 || e2 > 0 || e3 > 0) && (e1 < 0 || e2 < 0 || e3 < 0) {
                    continue;
                }
                continue 'dir;
            }
            if (e1 > 0) == (e2 > 0) && (e2 > 0) == (e3 > 0) {
                count += 1;
            }
        }
        return Some(count % 2 == 1);
    }
    None
}

/// Boolean of two closed, consistently oriented triangle meshes.
pub fn boolean(a: &Mesh, b: &Mesh, op: BoolOp) -> Result<Mesh, BoolError> {
    if a.is_empty() || b.is_empty() {
        return Ok(match op {
            BoolOp::Union => {
                if a.is_empty() {
                    b.clone()
                } else {
                    a.clone()
                }
            }
            BoolOp::Intersection => Mesh::new(),
            BoolOp::Difference => a.clone(),
        });
    }
    let (ba, bb) = (a.bbox(), b.bbox());
    if !ba.overlaps(&bb) {
        return Ok(match op {
            BoolOp::Union => {
                let mut m = a.clone();
                m.append(b);
                m
            }
            BoolOp::Intersection => Mesh::new(),
            BoolOp::Difference => a.clone(),
        });
    }
    let q = grid_quantum(&[a, b]);
    // Rounding the exact result back to the grid can, in rare near-degenerate
    // configurations, make sub-grid features touch or cross. Such results are
    // rejected and the operation is redone on a different grid.
    let mut last = None;
    for f in [1.0, 2.0, 4.0, 8.0, 16.0] {
        let r0 = boolean_q(a, b, op, q * f);
        let r = r0.and_then(|m| unclash(m, a, b, q * f));
        match r {
            Ok(m) => return Ok(m),
            Err(e) => {
                if e.msg.starts_with("operand") {
                    return Err(e);
                }
                last = Some(e);
            }
        }
    }
    Err(last.unwrap())
}

/// Rounding the exact result to the grid can make sub-grid features touch or
/// cross. Find such improper intersections among the new triangles and
/// remove them with tiny edge collapses.
fn unclash(m: Mesh, a: &Mesh, b: &Mesh, q: f64) -> Result<Mesh, BoolError> {
    let key = |me: &Mesh, t: &[u32; 3]| {
        let mut k = t.map(|i| me.pos[i as usize].map(|c| if c == 0.0 { 0u64 } else { c.to_bits() }));
        k.sort_unstable();
        k
    };
    let mut old: FxHashSet<[[u64; 3]; 3]> = crate::util::set();
    for me in [a, b] {
        for t in &me.tri {
            old.insert(key(me, t));
        }
    }
    let mut only: Vec<bool> = m.tri.iter().map(|t| !old.contains(&key(&m, t))).collect();
    let inv = 1.0 / q;
    let mut v: Vec<[i64; 3]> = m.pos.iter().map(|p| p.map(|c| crate::math::m::round(c * inv) as i64)).collect();
    if crate::selfx::clash_pairs(&v, &m.tri, Some(&only), 1).is_empty() {
        return Ok(m);
    }
    let mut t = m.tri.clone();
    let mut src: Vec<[f64; 3]> = t.iter().map(|tr| m.tri_normal(tr)).collect();
    // Clashes that cannot be removed are left in place: they are below the
    // grid step and the mesh is still a closed, oriented manifold.
    simplify::fix_clashes(&mut v, &mut t, &mut src, &mut only);
    let pos = v.iter().map(|g| [g[0] as f64 * q, g[1] as f64 * q, g[2] as f64 * q]).collect();
    let mut out = Mesh { pos, tri: t };
    out.compact();
    if !out.report().is_solid() {
        return Ok(m);
    }
    Ok(out)
}

/// Boolean on a given grid step `q` (must be a power of two).
pub fn boolean_q(a: &Mesh, b: &Mesh, op: BoolOp, q: f64) -> Result<Mesh, BoolError> {
    let s0 = snap_mesh(a, q, 0)?;
    let s1 = snap_mesh(b, q, 1)?;
    let nv0 = s0.v.len();
    let nv1 = s1.v.len();
    let mut cx =
        Ctx { s: [s0, s1], pts: Vec::new(), keys: map(), vpid: [vec![u32::MAX; nv0], vec![u32::MAX; nv1]], edge_pts: [map(), map()], reg: [map(), map()] };
    // Candidate pairs.
    let mut cand = Vec::new();
    let (glo, ghi) = (cx.s[1].lo, cx.s[1].hi);
    for t0 in 0..cx.s[0].t.len() as u32 {
        let (lo, hi) = cx.s[0].bb[t0 as usize];
        if (0..3).any(|k| lo[k] > ghi[k] || glo[k] > hi[k]) {
            continue;
        }
        cand.clear();
        cx.s[1].bvh.query(&lo, &hi, &mut cand);
        cand.sort_unstable();
        for &t1 in &cand {
            process_pair(&mut cx, t0, t1);
        }
    }
    // Local triangulations.
    let mut frags = [Frags { v: Vec::new(), src: Vec::new(), piece: map() }, Frags { v: Vec::new(), src: Vec::new(), piece: map() }];
    for m in 0..2 {
        let mut touched: Vec<u32> = cx.reg[m].keys().copied().collect();
        let mut ekeys: Vec<u32> = cx.edge_pts[m].keys().copied().collect();
        ekeys.sort_unstable();
        for e in ekeys {
            for &t in &cx.s[m].etris[e as usize] {
                if t != u32::MAX {
                    touched.push(t);
                }
            }
        }
        touched.sort_unstable();
        touched.dedup();
        let mut is_touched = vec![false; cx.s[m].t.len()];
        for &t in &touched {
            is_touched[t as usize] = true;
        }
        for t in 0..cx.s[m].t.len() as u32 {
            if is_touched[t as usize] {
                continue;
            }
            let tr = cx.s[m].t[t as usize];
            let v = [cx.vpid(m, tr[0]), cx.vpid(m, tr[1]), cx.vpid(m, tr[2])];
            frags[m].v.push(v);
            frags[m].src.push(t);
        }
        for &t in &touched {
            let tr = cx.s[m].t[t as usize];
            let corners = [cx.vpid(m, tr[0]), cx.vpid(m, tr[1]), cx.vpid(m, tr[2])];
            let cpts = cx.corners(m, t);
            let mut lists: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
            for j in 0..3 {
                let e = cx.s[m].tedge[t as usize][j];
                if let Some(l) = cx.edge_pts[m].get(&e) {
                    let mut l = l.clone();
                    l.sort_unstable();
                    l.dedup();
                    l.retain(|p| !corners.contains(p));
                    let (p, qv) = (cpts[j], cpts[(j + 1) % 3]);
                    let ax = (0..3).max_by_key(|&c| (qv[c] - p[c]).abs()).unwrap();
                    let incr = qv[ax] > p[ax];
                    let pts = &cx.pts;
                    l.sort_by(|&u, &v| {
                        let o = cmp_coord(&pts[u as usize], &pts[v as usize], ax);
                        if incr {
                            o
                        } else {
                            o.reverse()
                        }
                    });
                    lists[j] = l;
                }
            }
            let reg = cx.reg[m].get(&t).cloned().unwrap_or_default();
            let mut interior = reg.interior.clone();
            interior.sort_unstable();
            interior.dedup();
            interior.retain(|p| !corners.contains(p) && !lists.iter().any(|l| l.contains(p)));
            let mut cons = reg.cons.clone();
            cons.sort_unstable();
            cons.dedup();
            let (_, i, j) = proj_axes(&cx.s[m].nrm[t as usize]);
            let flip = orient2d_i(&cpts[0], &cpts[1], &cpts[2], i, j) < 0;
            let res = cdt::triangulate(&cx.pts, corners, [&lists[0], &lists[1], &lists[2]], &interior, &cons, (i, j), flip)
                .map_err(|e| err(format!("internal triangulation failure: {}", e), Some(m)))?;
            for tri in res.tris {
                frags[m].v.push(tri);
                frags[m].src.push(t);
            }
            for (pa, pb, c) in res.cons {
                let v = frags[m].piece.entry(ekey(pa, pb)).or_default();
                if !v.contains(&c) {
                    v.push(c);
                }
            }
        }
    }
    // Classification.
    let mut labels: [Vec<Label>; 2] = [Vec::new(), Vec::new()];
    for m in 0..2 {
        labels[m] = classify(&cx, &frags[m], m)?;
    }
    // Selection.
    let mut out_tris: Vec<[u32; 3]> = Vec::new();
    let mut origin: Vec<u8> = Vec::new();
    let mut srcn: Vec<[f64; 3]> = Vec::new();
    for m in 0..2 {
        for (f, &l) in labels[m].iter().enumerate() {
            let v = frags[m].v[f];
            let keep = match (op, m, l) {
                (BoolOp::Union, _, Label::Out) => Some(false),
                (BoolOp::Union, 0, Label::OnSame) => Some(false),
                (BoolOp::Intersection, _, Label::In) => Some(false),
                (BoolOp::Intersection, 0, Label::OnSame) => Some(false),
                (BoolOp::Difference, 0, Label::Out) => Some(false),
                (BoolOp::Difference, 0, Label::OnOpp) => Some(false),
                (BoolOp::Difference, 1, Label::In) => Some(true),
                _ => None,
            };
            if let Some(flip) = keep {
                out_tris.push(if flip { [v[0], v[2], v[1]] } else { v });
                origin.push(m as u8);
                let n = cx.s[m].nrm[frags[m].src[f] as usize];
                let sg = if flip { -1.0 } else { 1.0 };
                srcn.push([sg * n[0] as f64, sg * n[1] as f64, sg * n[2] as f64]);
            }
        }
    }
    assemble(&cx.pts, out_tris, &origin, srcn, q)
}

fn classify(cx: &Ctx, fr: &Frags, m: usize) -> Result<Vec<Label>, BoolError> {
    let n = fr.v.len();
    let mut lab = vec![Label::Unknown; n];
    let me = &cx.s[m];
    let other = &cx.s[1 - m];
    // 1. Coplanar overlaps.
    for f in 0..n {
        let t = fr.src[f];
        let reg = match cx.reg[m].get(&t) {
            Some(r) if !r.copl.is_empty() => r,
            _ => continue,
        };
        let (_, i, j) = proj_axes(&me.nrm[t as usize]);
        for &g in &reg.copl {
            let gt = other.t[g as usize];
            let gp = [other.v[gt[0] as usize], other.v[gt[1] as usize], other.v[gt[2] as usize]];
            let gh = [HP::explicit(gp[0]), HP::explicit(gp[1]), HP::explicit(gp[2])];
            let sg = orient2d_i(&gp[0], &gp[1], &gp[2], i, j);
            if sg == 0 {
                continue;
            }
            let inside = fr.v[f].iter().all(|&p| {
                let ph = &cx.pts[p as usize];
                (0..3).all(|e| sg * orient2d(&gh[e], &gh[(e + 1) % 3], ph, i, j) >= 0)
            });
            if inside {
                let nm = &me.nrm[t as usize];
                let ng = &other.nrm[g as usize];
                let dotp = nm[0] as f64 * ng[0] as f64 + nm[1] as f64 * ng[1] as f64 + nm[2] as f64 * ng[2] as f64;
                lab[f] = if dotp > 0.0 { Label::OnSame } else { Label::OnOpp };
                break;
            }
        }
    }
    // 2. Patches over non-intersection edges.
    let mut emap: FxHashMap<(u32, u32), Vec<u32>> = map_cap(n * 2);
    for f in 0..n {
        if lab[f] != Label::Unknown {
            continue;
        }
        let v = fr.v[f];
        for j in 0..3 {
            emap.entry(ekey(v[j], v[(j + 1) % 3])).or_default().push(f as u32);
        }
    }
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut ekeys: Vec<_> = emap.keys().copied().collect();
    ekeys.sort_unstable();
    for k in &ekeys {
        if fr.piece.contains_key(k) {
            continue;
        }
        let fs = &emap[k];
        for w in fs.windows(2) {
            let (ra, rb) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
            if ra != rb {
                parent[ra.max(rb) as usize] = ra.min(rb);
            }
        }
    }
    // 3. Local votes at intersection edges.
    let mut vote: FxHashMap<u32, (u32, u32)> = map();
    for f in 0..n {
        if lab[f] != Label::Unknown {
            continue;
        }
        let v = fr.v[f];
        for j in 0..3 {
            let (p, q) = (v[j], v[(j + 1) % 3]);
            let ctxs = match fr.piece.get(&ekey(p, q)) {
                Some(c) => c,
                None => continue,
            };
            let r = v[(j + 2) % 3];
            if let Some(inside) = local_side(cx, m, ctxs, &cx.pts[r as usize])? {
                let root = find(&mut parent, f as u32);
                let e = vote.entry(root).or_insert((0, 0));
                if inside {
                    e.0 += 1
                } else {
                    e.1 += 1
                }
            }
        }
    }
    let mut patch_label: FxHashMap<u32, Label> = map();
    let mut roots: Vec<u32> = vote.keys().copied().collect();
    roots.sort_unstable();
    for r in roots {
        let (i, o) = vote[&r];
        if i > 0 && o > 0 {
            return Err(err("inconsistent inside/outside classification; an operand probably intersects itself", None));
        }
        patch_label.insert(r, if i > 0 { Label::In } else { Label::Out });
    }
    // 4. Remaining patches: exact ray parity from an original vertex.
    for f in 0..n {
        if lab[f] != Label::Unknown {
            continue;
        }
        let root = find(&mut parent, f as u32);
        if let Some(&l) = patch_label.get(&root) {
            lab[f] = l;
            continue;
        }
        // Find a usable explicit vertex in this patch.
        let mut res = None;
        for g in f..n {
            if lab[g] != Label::Unknown || find(&mut parent, g as u32) != root {
                continue;
            }
            for &p in &fr.v[g] {
                let hp = &cx.pts[p as usize];
                if !hp.is_explicit() {
                    continue;
                }
                let pi = [hp.n[0] as i64, hp.n[1] as i64, hp.n[2] as i64];
                if let Some(inside) = point_inside(other, &pi) {
                    res = Some(inside);
                    break;
                }
            }
            if res.is_some() {
                break;
            }
        }
        let l = match res {
            Some(true) => Label::In,
            Some(false) => Label::Out,
            None => return Err(err("could not classify a surface patch (it lies entirely on the other operand)", Some(m))),
        };
        patch_label.insert(root, l);
        lab[f] = l;
    }
    Ok(lab)
}

/// Is a fragment with apex r (adjacent to a piece with contexts `ctxs`)
/// inside the other solid? None if undecidable from this piece.
fn local_side(cx: &Ctx, m: usize, ctxs: &[u32], r: &HP) -> Result<Option<bool>, BoolError> {
    let other = &cx.s[1 - m];
    let tri_pts = |g: u32| {
        let t = other.t[g as usize];
        [other.v[t[0] as usize], other.v[t[1] as usize], other.v[t[2] as usize]]
    };
    let mut tris: Vec<u32> = ctxs.iter().map(|c| c / 2).collect();
    tris.sort_unstable();
    tris.dedup();
    // Triangles of the other solid that lie in one plane with the same
    // orientation act as one face (this happens with sliver triangles).
    let mut groups: Vec<Vec<u32>> = Vec::new();
    for &g in &tris {
        let p = tri_pts(g);
        let n = normal_i(&p[0], &p[1], &p[2]);
        let found = groups.iter_mut().find(|grp| {
            let q = tri_pts(grp[0]);
            let nq = normal_i(&q[0], &q[1], &q[2]);
            p.iter().all(|x| orient3d(&q[0], &q[1], &q[2], x) == 0) && (n[0] * nq[0] + n[1] * nq[1] + n[2] * nq[2]) > 0
        });
        match found {
            Some(grp) => grp.push(g),
            None => groups.push(vec![g]),
        }
    }
    match groups.len() {
        1 => {
            let p = tri_pts(groups[0][0]);
            let s = orient3d_h(&p[0], &p[1], &p[2], r);
            Ok(if s == 0 { None } else { Some(s < 0) })
        }
        2 => {
            let p1 = tri_pts(groups[0][0]);
            let p2 = tri_pts(groups[1][0]);
            // Convexity: on which side of face 1 does face 2 lie?
            let mut conv = 0;
            for &g in &groups[1] {
                for x in tri_pts(g) {
                    let o = orient3d(&p1[0], &p1[1], &p1[2], &x);
                    if o != 0 {
                        if conv != 0 && o != conv {
                            return Ok(None);
                        }
                        conv = o;
                    }
                }
            }
            let s1 = orient3d_h(&p1[0], &p1[1], &p1[2], r);
            let s2 = orient3d_h(&p2[0], &p2[1], &p2[2], r);
            if s1 == 0 && s2 == 0 {
                return Ok(None);
            }
            Ok(Some(if conv == 0 {
                if s1 == 0 {
                    s2 < 0
                } else {
                    s1 < 0
                }
            } else if conv < 0 {
                s1 < 0 && s2 < 0
            } else {
                s1 < 0 || s2 < 0
            }))
        }
        _ => Err(err("the other operand is non-manifold along an intersection curve", Some(1 - m))),
    }
}

/// Build the output mesh: compact, split non-manifold sheets, round, clean, validate.
fn assemble(pts: &[HP], mut tris: Vec<[u32; 3]>, origin: &[u8], mut srcn: Vec<[f64; 3]>, q: f64) -> Result<Mesh, BoolError> {
    // Compact point ids in first-use order.
    let mut remap: FxHashMap<u32, u32> = map_cap(tris.len());
    let mut src: Vec<u32> = Vec::new();
    for t in tris.iter_mut() {
        for x in t.iter_mut() {
            let n = src.len() as u32;
            let id = *remap.entry(*x).or_insert(n);
            if id == n {
                src.push(*x);
            }
            *x = id;
        }
    }
    let order = |u: u32, v: u32, thirds: &[u32]| radial_order(pts, &src, u, v, thirds);
    let copies = cleanup::split_nonmanifold(src.len(), &mut tris, &order, origin).map_err(|e| err(e, None))?;
    let mut v: Vec<[i64; 3]> = copies.iter().map(|&c| pts[src[c as usize] as usize].round()).collect();
    let mut exact: Vec<[f64; 3]> = copies.iter().map(|&c| pts[src[c as usize] as usize].approx()).collect();
    // Distinct exact points closer than the grid step can round to the same
    // grid point. Weld them, drop what collapsed, and re-split any edge that
    // became non-manifold (using the rounded geometry).
    // If welding produces something that cannot be split back into a
    // manifold, keep the unwelded mesh (later repairs handle it).
    let mut org: Vec<u8> = origin.to_vec();
    let (mut wt, mut ws) = (tris.clone(), srcn.clone());
    if weld_grid(&v, &mut wt, &mut ws, &mut org) {
        let gp: Vec<HP> = v.iter().map(|g| HP::explicit(*g)).collect();
        let ident: Vec<u32> = (0..v.len() as u32).collect();
        let order2 = |a: u32, b: u32, thirds: &[u32]| radial_order(&gp, &ident, a, b, thirds);
        if let Ok(copies2) = cleanup::split_nonmanifold(v.len(), &mut wt, &order2, &org) {
            v = copies2.iter().map(|&c| v[c as usize]).collect();
            exact = copies2.iter().map(|&c| exact[c as usize]).collect();
            tris = wt;
            srcn = ws;
        }
    }
    simplify::collapse_short(&mut v, &exact, &mut tris, &mut srcn, 1.5);
    simplify::repair(&v, &mut tris, &mut srcn);
    simplify::simplify_exact(&v, &mut tris, &mut srcn);
    simplify::flip_planar(&v, &mut tris);
    cleanup::fix_degenerate(&v, &mut tris);
    remove_flat_pairs(&mut tris);
    drop_zero_volume_components(&v, &mut tris);
    let mut mesh = Mesh { pos: v.iter().map(|g| [g[0] as f64 * q, g[1] as f64 * q, g[2] as f64 * q]).collect(), tri: tris };
    mesh.compact();
    let rep = mesh.report();
    if !rep.is_solid() {
        return Err(err(format!("result failed validation: {}", rep.problems()), None));
    }
    Ok(mesh)
}

/// Merge vertices with equal grid coordinates; drop triangles that became
/// degenerate and pairs of coincident opposite triangles. True if changed.
fn weld_grid(v: &[[i64; 3]], tris: &mut Vec<[u32; 3]>, srcn: &mut Vec<[f64; 3]>, org: &mut Vec<u8>) -> bool {
    let mut first: FxHashMap<[i64; 3], u32> = map_cap(v.len());
    let mut rep: Vec<u32> = Vec::with_capacity(v.len());
    let mut changed = false;
    for (i, g) in v.iter().enumerate() {
        let r = *first.entry(*g).or_insert(i as u32);
        rep.push(r);
    }
    let mut used = vec![false; v.len()];
    for t in tris.iter() {
        for &x in t {
            used[x as usize] = true;
        }
    }
    for (i, &r) in rep.iter().enumerate() {
        if r != i as u32 && used[i] && used[r as usize] {
            changed = true;
        }
    }
    if !changed {
        return false;
    }
    let mut nt = Vec::with_capacity(tris.len());
    let mut ns = Vec::with_capacity(tris.len());
    let mut no = Vec::with_capacity(tris.len());
    for (i, t) in tris.iter().enumerate() {
        let r = t.map(|x| rep[x as usize]);
        if r[0] == r[1] || r[1] == r[2] || r[0] == r[2] {
            continue;
        }
        nt.push(r);
        ns.push(srcn[i]);
        no.push(org[i]);
    }
    // Remove coincident opposite pairs (zero-thickness fins).
    let mut seen: FxHashMap<[u32; 3], usize> = map_cap(nt.len());
    let mut kill = vec![false; nt.len()];
    for (i, r) in nt.iter().enumerate() {
        let mut c = *r;
        c.sort_unstable();
        if let Some(&j) = seen.get(&c) {
            kill[i] = true;
            kill[j] = true;
            seen.remove(&c);
        } else {
            seen.insert(c, i);
        }
    }
    *tris = nt.iter().zip(&kill).filter(|(_, k)| !**k).map(|(t, _)| *t).collect();
    *srcn = ns.iter().zip(&kill).filter(|(_, k)| !**k).map(|(t, _)| *t).collect();
    *org = no.iter().zip(&kill).filter(|(_, k)| !**k).map(|(t, _)| *t).collect();
    true
}

/// Sort third vertices by angle around the directed edge u->v (exact).
fn radial_order(pts: &[HP], src: &[u32], u: u32, v: u32, thirds: &[u32]) -> Option<Vec<usize>> {
    let p = |i: u32| &pts[src[i as usize] as usize];
    let (pu, pv) = (p(u), p(v));
    let w0 = p(thirds[0]);
    // An explicit point off the plane (u, v, w0) to decide angle 0 vs pi.
    const FAR: [[i64; 3]; 4] = [[0, 0, 0], [1 << 28, 0, 0], [0, 1 << 28, 0], [0, 0, 1 << 28]];
    let x = FAR.iter().map(|f| HP::explicit(*f)).find(|x| orient3d_hp(pu, pv, w0, x) != 0)?;
    let ref0 = orient3d_hp(pu, pv, &x, w0);
    let half = |w: &HP| -> Option<u8> {
        let s = orient3d_hp(pu, pv, w0, w);
        if s > 0 {
            Some(1)
        } else if s < 0 {
            Some(3)
        } else {
            let t = orient3d_hp(pu, pv, &x, w);
            if t == 0 {
                None
            } else if t == ref0 {
                Some(0)
            } else {
                Some(2)
            }
        }
    };
    let mut items: Vec<(u8, usize)> = Vec::new();
    for (i, &t) in thirds.iter().enumerate() {
        items.push((half(p(t))?, i));
    }
    let mut failed = false;
    items.sort_by(|a, b| {
        if a.0 != b.0 {
            return a.0.cmp(&b.0);
        }
        if a.1 == b.1 || a.0 == 0 || a.0 == 2 {
            return a.1.cmp(&b.1);
        }
        let s = orient3d_hp(pu, pv, p(thirds[a.1]), p(thirds[b.1]));
        match s {
            1 => Ordering::Less,
            -1 => Ordering::Greater,
            _ => {
                failed = true;
                a.1.cmp(&b.1)
            }
        }
    });
    if failed {
        return None;
    }
    Some(items.into_iter().map(|x| x.1).collect())
}

/// Remove connected components whose exact (grid) volume is zero: these are
/// sliver shells that collapsed when rounded to the grid.
fn drop_zero_volume_components(v: &[[i64; 3]], tris: &mut Vec<[u32; 3]>) {
    if tris.is_empty() {
        return;
    }
    let tmp = Mesh { pos: vec![[0.0; 3]; v.len()], tri: tris.clone() };
    let (lab, n) = crate::mesh::components(&tmp);
    if n == 0 {
        return;
    }
    let mut vol = vec![0i128; n];
    let mut area = vec![0f64; n];
    for (t, &l) in tris.iter().zip(&lab) {
        let (a, b, c) = (&v[t[0] as usize], &v[t[1] as usize], &v[t[2] as usize]);
        vol[l as usize] += orient3d_val(&[0, 0, 0], a, b, c);
        let f = |p: &[i64; 3]| [p[0] as f64, p[1] as f64, p[2] as f64];
        let cr = crate::math::cross(crate::math::sub(f(b), f(a)), crate::math::sub(f(c), f(a)));
        area[l as usize] += 0.5 * crate::math::len(cr);
    }
    // A shell thinner than about half a grid step is a rounding artefact
    // (collapsed sliver), whatever the sign of its volume.
    let keep: Vec<bool> = (0..n).map(|l| (vol[l].unsigned_abs() as f64) / 6.0 >= 0.5 * area[l] && vol[l] != 0).collect();
    let mut k = 0;
    tris.retain(|_| {
        k += 1;
        keep[lab[k - 1] as usize]
    });
}

/// Union of many meshes, reduced pairwise in a balanced tree. Meshes whose
/// bounding boxes are disjoint from everything else are merged directly.
pub fn union_all(meshes: Vec<Mesh>) -> Result<Mesh, BoolError> {
    let mut list: Vec<Mesh> = meshes.into_iter().filter(|m| !m.is_empty()).collect();
    if list.is_empty() {
        return Ok(Mesh::new());
    }
    while list.len() > 1 {
        let mut next = Vec::with_capacity(list.len() / 2 + 1);
        let mut it = list.into_iter();
        while let Some(a) = it.next() {
            match it.next() {
                Some(b) => next.push(boolean(&a, &b, BoolOp::Union)?),
                None => next.push(a),
            }
        }
        list = next;
    }
    Ok(list.pop().unwrap())
}

/// Bounding box of a mesh as used by the boolean fast paths.
pub fn bbox_of(m: &Mesh) -> Bbox {
    m.bbox()
}

#[allow(dead_code)]
fn approx(p: &HP) -> V3 {
    p.approx()
}
