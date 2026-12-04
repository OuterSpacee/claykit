//! Mesh repair and geometry-preserving simplification on the integer grid.
//!
//! * `repair` removes triangles that rounding made degenerate or inverted
//!   (relative to the plane they came from) with small local edge collapses
//!   and flips.
//! * `simplify_exact` removes vertices whose removal leaves every remaining
//!   triangle in exactly the same plane (interior vertices of flat regions and
//!   vertices on straight creases), so repeated booleans do not accumulate
//!   fragments.
//! * `flip_planar` improves triangle shapes inside flat regions.
//!
//! All operations keep the mesh a closed, oriented 2-manifold.

use crate::util::{map, FxHashMap};

type P = [i64; 3];

#[inline]
fn nrm(a: &P, b: &P, c: &P) -> [i128; 3] {
    let ba = [(b[0] - a[0]) as i128, (b[1] - a[1]) as i128, (b[2] - a[2]) as i128];
    let ca = [(c[0] - a[0]) as i128, (c[1] - a[1]) as i128, (c[2] - a[2]) as i128];
    [ba[1] * ca[2] - ba[2] * ca[1], ba[2] * ca[0] - ba[0] * ca[2], ba[0] * ca[1] - ba[1] * ca[0]]
}

#[inline]
fn same_dir(a: &[i128; 3], b: &[i128; 3]) -> bool {
    if *b == [0, 0, 0] || *a == [0, 0, 0] {
        return false;
    }
    let c = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    c == [0, 0, 0] && a[0] * b[0] + a[1] * b[1] + a[2] * b[2] > 0
}

#[inline]
fn agrees(n: &[i128; 3], s: &[f64; 3]) -> bool {
    if *n == [0, 0, 0] {
        return false;
    }
    n[0] as f64 * s[0] + n[1] as f64 * s[1] + n[2] as f64 * s[2] > 0.0
}

/// Triangle mesh with vertex->triangle incidence, for local edits.
type FlipOk<'b> = &'b dyn Fn(&Edit, [u32; 3], [u32; 3]) -> bool;

struct Edit<'a> {
    v: &'a [P],
    t: Vec<[u32; 3]>,
    alive: Vec<bool>,
    vt: Vec<Vec<u32>>,
    src: Vec<[f64; 3]>,
}

impl<'a> Edit<'a> {
    fn new(v: &'a [P], t: Vec<[u32; 3]>, src: Vec<[f64; 3]>) -> Edit<'a> {
        let mut vt = vec![Vec::new(); v.len()];
        for (i, tr) in t.iter().enumerate() {
            for &x in tr {
                vt[x as usize].push(i as u32);
            }
        }
        let n = t.len();
        Edit { v, t, alive: vec![true; n], vt, src }
    }
    fn tris_of(&self, x: u32) -> Vec<u32> {
        let mut r: Vec<u32> = self.vt[x as usize].iter().copied().filter(|&i| self.alive[i as usize] && self.t[i as usize].contains(&x)).collect();
        r.sort_unstable();
        r.dedup();
        r
    }
    fn neighbors(&self, x: u32) -> Vec<u32> {
        let mut s: Vec<u32> = self.tris_of(x).iter().flat_map(|&i| self.t[i as usize]).filter(|&y| y != x).collect();
        s.sort_unstable();
        s.dedup();
        s
    }
    fn n(&self, tr: &[u32; 3]) -> [i128; 3] {
        nrm(&self.v[tr[0] as usize], &self.v[tr[1] as usize], &self.v[tr[2] as usize])
    }
    /// Check (and optionally apply) collapsing v into u. `ok` decides whether a
    /// changed triangle (old, new, triangle index) is acceptable.
    fn collapse(&mut self, v: u32, u: u32, ok: &dyn Fn(&Self, u32, &[u32; 3]) -> bool, apply: bool) -> bool {
        let tv = self.tris_of(v);
        let shared: Vec<u32> = tv.iter().copied().filter(|&i| self.t[i as usize].contains(&u)).collect();
        if shared.len() != 2 {
            return false;
        }
        let apex: Vec<u32> = shared.iter().map(|&i| self.t[i as usize].iter().copied().find(|&x| x != u && x != v).unwrap()).collect();
        if apex[0] == apex[1] {
            return false;
        }
        let nv = self.neighbors(v);
        let nu = self.neighbors(u);
        let common: Vec<u32> = nv.iter().copied().filter(|x| nu.binary_search(x).is_ok()).collect();
        let mut want = apex.clone();
        want.sort_unstable();
        if common != want {
            return false;
        }
        // A closed surface must keep at least 4 vertices per component.
        if nv.len() < 3 || nu.len() < 3 {
            return false;
        }
        let mut changed = Vec::new();
        for &i in &tv {
            if shared.contains(&i) {
                continue;
            }
            let mut nt = self.t[i as usize];
            for x in nt.iter_mut() {
                if *x == v {
                    *x = u;
                }
            }
            if !ok(self, i, &nt) {
                return false;
            }
            changed.push((i, nt));
        }
        if apply {
            for &i in &shared {
                self.alive[i as usize] = false;
            }
            for (i, nt) in changed {
                self.t[i as usize] = nt;
                self.vt[u as usize].push(i);
            }
        }
        true
    }
    /// Flip edge (a, b) shared by triangles t1 = (a, b, c) and t2 = (b, a, d).
    fn flip(&mut self, t1: u32, a: u32, b: u32, ok: FlipOk, apply: bool) -> bool {
        let c = self.t[t1 as usize].iter().copied().find(|&x| x != a && x != b).unwrap();
        let t2 = match self.tris_of(a).into_iter().find(|&i| {
            let tr = self.t[i as usize];
            i != t1 && (0..3).any(|j| tr[j] == b && tr[(j + 1) % 3] == a)
        }) {
            Some(x) => x,
            None => return false,
        };
        let d = self.t[t2 as usize].iter().copied().find(|&x| x != a && x != b).unwrap();
        if c == d || self.neighbors(c).binary_search(&d).is_ok() {
            return false;
        }
        let n1 = [c, a, d];
        let n2 = [d, b, c];
        if !ok(self, n1, n2) {
            return false;
        }
        if apply {
            self.t[t1 as usize] = n1;
            self.t[t2 as usize] = n2;
            self.vt[d as usize].push(t1);
            self.vt[c as usize].push(t2);
        }
        true
    }
    fn finish(self) -> (Vec<[u32; 3]>, Vec<[f64; 3]>) {
        let mut t = Vec::new();
        let mut s = Vec::new();
        for i in 0..self.t.len() {
            if self.alive[i] {
                t.push(self.t[i]);
                s.push(self.src[i]);
            }
        }
        (t, s)
    }
}

fn edge_len2(v: &[P], a: u32, b: u32) -> i128 {
    (0..3).map(|k| (v[a as usize][k] - v[b as usize][k]) as i128).map(|d| d * d).sum()
}

/// Fix triangles that are degenerate or face against their source normal.
/// Returns the number of bad triangles left.
pub fn repair(v: &[P], t: &mut Vec<[u32; 3]>, src: &mut Vec<[f64; 3]>) -> usize {
    let mut e = Edit::new(v, std::mem::take(t), std::mem::take(src));
    let good = |e: &Edit, i: usize| agrees(&e.n(&e.t[i]), &e.src[i]);
    let ok_c = |e: &Edit, i: u32, nt: &[u32; 3]| agrees(&e.n(nt), &e.src[i as usize]);
    for _pass in 0..32 {
        let bad: Vec<u32> = (0..e.t.len()).filter(|&i| e.alive[i] && !good(&e, i)).map(|i| i as u32).collect();
        if bad.is_empty() {
            break;
        }
        let mut progress = false;
        for bi in bad {
            if !e.alive[bi as usize] || good(&e, bi as usize) {
                continue;
            }
            let tr = e.t[bi as usize];
            // Edges sorted by length, shortest first.
            let mut edges: Vec<(i128, u32, u32)> = (0..3).map(|j| (edge_len2(v, tr[j], tr[(j + 1) % 3]), tr[j], tr[(j + 1) % 3])).collect();
            edges.sort();
            let mut done = false;
            for &(l2, a, b) in &edges {
                // Only tiny edges: collapsing must not visibly move geometry.
                if l2 > 64 {
                    break;
                }
                for (x, y) in [(a, b), (b, a)] {
                    if e.collapse(x, y, &ok_c, false) {
                        e.collapse(x, y, &ok_c, true);
                        done = true;
                        break;
                    }
                }
                if done {
                    break;
                }
            }
            if !done {
                // Flip the longest edge (cap triangles).
                let (_, a, b) = edges[2];
                let t1 = bi;
                // Orient (a, b) as it appears in t1.
                let (a, b) = if (0..3).any(|j| tr[j] == a && tr[(j + 1) % 3] == b) { (a, b) } else { (b, a) };
                let other = e.tris_of(a).into_iter().find(|&i| {
                    let q = e.t[i as usize];
                    i != t1 && (0..3).any(|j| q[j] == b && q[(j + 1) % 3] == a)
                });
                if let Some(o) = other {
                    let s = e.src[o as usize];
                    let ok_f = move |e: &Edit, n1: [u32; 3], n2: [u32; 3]| agrees(&e.n(&n1), &s) && agrees(&e.n(&n2), &s);
                    if e.flip(t1, a, b, &ok_f, false) {
                        e.flip(t1, a, b, &ok_f, true);
                        e.src[t1 as usize] = s;
                        done = true;
                    }
                }
            }
            progress |= done;
        }
        if !progress {
            break;
        }
    }
    let left = (0..e.t.len()).filter(|&i| e.alive[i] && !good(&e, i)).count();
    let (nt, ns) = e.finish();
    *t = nt;
    *src = ns;
    left
}

/// Collapse edges shorter than `thresh` grid units (measured on the unrounded
/// positions `exact`), so clusters of points closer than the grid step become
/// one vertex before they can collide after rounding.
pub fn collapse_short(v: &mut [P], exact: &[[f64; 3]], t: &mut Vec<[u32; 3]>, src: &mut Vec<[f64; 3]>, thresh: f64) {
    let th2 = thresh * thresh;
    let mut edges: Vec<(u32, u32)> = Vec::new();
    for tr in t.iter() {
        for j in 0..3 {
            let (a, b) = (tr[j], tr[(j + 1) % 3]);
            if a < b {
                let d = crate::math::sub(exact[a as usize], exact[b as usize]);
                if crate::math::dot(d, d) < th2 {
                    edges.push((a, b));
                }
            }
        }
    }
    if edges.is_empty() {
        return;
    }
    edges.sort_unstable();
    let vv: Vec<P> = v.to_vec();
    let mut e = Edit::new(&vv, std::mem::take(t), std::mem::take(src));
    let mut target: FxHashMap<u32, P> = map();
    for (a, b) in edges {
        if e.tris_of(a).is_empty() || e.tris_of(b).is_empty() {
            continue;
        }
        // Keep the vertex whose rounded position keeps all triangles facing right.
        for (x, y) in [(a, b), (b, a)] {
            let ok = |e: &Edit, i: u32, nt: &[u32; 3]| agrees(&e.n(nt), &e.src[i as usize]);
            if e.collapse(x, y, &ok, false) {
                e.collapse(x, y, &ok, true);
                target.insert(x, vv[y as usize]);
                break;
            }
        }
    }
    let (nt, ns) = e.finish();
    *t = nt;
    *src = ns;
}

/// Remove vertices whose removal keeps every triangle in its exact plane.
pub fn simplify_exact(v: &[P], t: &mut Vec<[u32; 3]>, src: &mut Vec<[f64; 3]>) {
    let mut e = Edit::new(v, std::mem::take(t), std::mem::take(src));
    let ok = |e: &Edit, i: u32, nt: &[u32; 3]| {
        let old = e.n(&e.t[i as usize]);
        same_dir(&old, &e.n(nt))
    };
    for _pass in 0..8 {
        let mut changed = false;
        for x in 0..v.len() as u32 {
            if e.tris_of(x).is_empty() {
                continue;
            }
            // Quick test: are all incident triangles in at most two planes?
            let tv = e.tris_of(x);
            let mut planes: Vec<[i128; 3]> = Vec::new();
            for &i in &tv {
                let n = e.n(&e.t[i as usize]);
                if !planes.iter().any(|p| same_dir(p, &n)) {
                    planes.push(n);
                    if planes.len() > 2 {
                        break;
                    }
                }
            }
            if planes.len() > 2 {
                continue;
            }
            for u in e.neighbors(x) {
                if e.collapse(x, u, &ok, false) {
                    e.collapse(x, u, &ok, true);
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let (nt, ns) = e.finish();
    *t = nt;
    *src = ns;
}

/// Improve triangle shapes inside flat regions by edge flips (exactly
/// geometry-preserving: both triangles stay in the same plane).
pub fn flip_planar(v: &[P], t: &mut [[u32; 3]]) {
    let fp = |i: u32| [v[i as usize][0] as f64, v[i as usize][1] as f64, v[i as usize][2] as f64];
    let angle = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| -> f64 {
        // Angle at a.
        let u = crate::math::sub(b, a);
        let w = crate::math::sub(c, a);
        let d = crate::math::dot(u, w) / (crate::math::len(u) * crate::math::len(w)).max(1e-300);
        crate::math::m::acos(d.clamp(-1.0, 1.0))
    };
    let mut emap: FxHashMap<(u32, u32), u32> = map();
    for (i, tr) in t.iter().enumerate() {
        for j in 0..3 {
            emap.insert((tr[j], tr[(j + 1) % 3]), i as u32);
        }
    }
    let mut queue: Vec<(u32, u32)> = emap.keys().copied().filter(|(a, b)| a < b).collect();
    queue.sort_unstable();
    let mut budget = queue.len() * 8 + 64;
    while let Some((a, b)) = queue.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let (t1, t2) = match (emap.get(&(a, b)), emap.get(&(b, a))) {
            (Some(&x), Some(&y)) => (x, y),
            _ => continue,
        };
        let c = t[t1 as usize].iter().copied().find(|&x| x != a && x != b).unwrap();
        let d = t[t2 as usize].iter().copied().find(|&x| x != a && x != b).unwrap();
        if c == d || emap.contains_key(&(c, d)) || emap.contains_key(&(d, c)) {
            continue;
        }
        let (pa, pb, pc, pd) = (&v[a as usize], &v[b as usize], &v[c as usize], &v[d as usize]);
        let n1 = nrm(pa, pb, pc);
        let n2 = nrm(pb, pa, pd);
        if !same_dir(&n1, &n2) {
            continue;
        }
        let m1 = nrm(pc, pa, pd);
        let m2 = nrm(pd, pb, pc);
        if !same_dir(&n1, &m1) || !same_dir(&n1, &m2) {
            continue;
        }
        // Delaunay criterion: opposite angles sum > pi (with margin).
        let s = angle(fp(c), fp(a), fp(b)) + angle(fp(d), fp(b), fp(a));
        if s <= std::f64::consts::PI + 1e-9 {
            continue;
        }
        for (x, y) in [(a, b), (b, c), (c, a), (b, a), (a, d), (d, b)] {
            emap.remove(&(x, y));
        }
        t[t1 as usize] = [c, a, d];
        t[t2 as usize] = [d, b, c];
        for (i, tr) in [(t1, [c, a, d]), (t2, [d, b, c])] {
            for j in 0..3 {
                emap.insert((tr[j], tr[(j + 1) % 3]), i);
            }
        }
        for (x, y) in [(a, d), (d, b), (b, c), (c, a)] {
            queue.push(if x < y { (x, y) } else { (y, x) });
        }
    }
}

/// Distinct vertices that rounded to the same grid point are moved to a free
/// neighbouring grid point (one grid step), keeping every incident triangle
/// non-degenerate and facing its source normal. Returns how many duplicates remain.
pub fn nudge_duplicates(v: &mut [P], t: &[[u32; 3]], src: &[[f64; 3]]) -> usize {
    let mut vt: Vec<Vec<u32>> = vec![Vec::new(); v.len()];
    let mut used = vec![false; v.len()];
    for (i, tr) in t.iter().enumerate() {
        for &x in tr {
            vt[x as usize].push(i as u32);
            used[x as usize] = true;
        }
    }
    let mut occ: FxHashMap<P, u32> = map();
    let mut dups = Vec::new();
    for (i, p) in v.iter().enumerate() {
        if !used[i] {
            continue;
        }
        if occ.contains_key(p) {
            dups.push(i as u32);
        } else {
            occ.insert(*p, i as u32);
        }
    }
    let mut offs: Vec<[i64; 3]> = Vec::new();
    for r in 1..=2i64 {
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    if dx.abs().max(dy.abs()).max(dz.abs()) == r {
                        offs.push([dx, dy, dz]);
                    }
                }
            }
        }
    }
    offs.sort_by_key(|o| (o[0].abs() + o[1].abs() + o[2].abs(), *o));
    let mut left = 0;
    for x in dups {
        let base = v[x as usize];
        let mut moved = false;
        for o in &offs {
            let np = [base[0] + o[0], base[1] + o[1], base[2] + o[2]];
            if occ.contains_key(&np) {
                continue;
            }
            let ok = vt[x as usize].iter().all(|&ti| {
                let tr = t[ti as usize];
                let q = tr.map(|y| if y == x { np } else { v[y as usize] });
                agrees(&nrm(&q[0], &q[1], &q[2]), &src[ti as usize])
            });
            if ok {
                // The moved star must not cut through any nearby triangle.
                let old = v[x as usize];
                v[x as usize] = np;
                let mut lo = np;
                let mut hi = np;
                for &ti in &vt[x as usize] {
                    for &y in &t[ti as usize] {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v[y as usize][k]);
                            hi[k] = hi[k].max(v[y as usize][k]);
                        }
                    }
                }
                let clash = vt[x as usize].iter().any(|&ti| {
                    t.iter().enumerate().any(|(j, tj)| {
                        j as u32 != ti
                            && tj.iter().any(|&y| (0..3).all(|k| v[y as usize][k] >= lo[k] - 2 && v[y as usize][k] <= hi[k] + 2))
                            && crate::selfx::tris_clash(t[ti as usize], *tj, v)
                    })
                });
                if clash {
                    v[x as usize] = old;
                    continue;
                }
                occ.insert(np, x);
                moved = true;
                break;
            }
        }
        if !moved {
            left += 1;
        }
    }
    left
}

/// Remove improper self-intersections that rounding to the grid created, by
/// collapsing short edges of the triangles involved. `only` flags the
/// triangles that may be involved (new ones). Returns the clashes left.
pub fn fix_clashes(v: &mut [P], t: &mut Vec<[u32; 3]>, src: &mut Vec<[f64; 3]>, only: &mut Vec<bool>) -> usize {
    for _round in 0..16 {
        let pairs = crate::selfx::clash_pairs(v, t, Some(only), 100_000);
        if pairs.is_empty() {
            return 0;
        }
        if collapse_clashing(v, t, src, only, &pairs) > 0 {
            continue;
        }
        if nudge_clashing(v, t, src, only, &pairs) == 0 {
            return pairs.len();
        }
    }
    crate::selfx::clash_pairs(v, t, Some(only), 100_000).len()
}

fn collapse_clashing(v: &[P], t: &mut Vec<[u32; 3]>, src: &mut Vec<[f64; 3]>, only: &mut Vec<bool>, pairs: &[(u32, u32)]) -> usize {
    let mut edges: Vec<(i128, u32, u32)> = Vec::new();
    for &(i, j) in pairs {
        for ti in [i, j] {
            let tr = t[ti as usize];
            for k in 0..3 {
                let (a, b) = (tr[k].min(tr[(k + 1) % 3]), tr[k].max(tr[(k + 1) % 3]));
                let l = edge_len2(v, a, b);
                if l <= 16 * 16 {
                    edges.push((l, a, b));
                }
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut fl = std::mem::take(only);
    let mut e = Edit::new(v, std::mem::take(t), std::mem::take(src));
    let mut touched: crate::util::FxHashSet<u32> = crate::util::set();
    let mut done = 0;
    for (_, a, b) in edges {
        if touched.contains(&a) || touched.contains(&b) {
            continue;
        }
        for (x, y) in [(a, b), (b, a)] {
            let ok = |e: &Edit, i: u32, nt: &[u32; 3]| agrees(&e.n(nt), &e.src[i as usize]);
            if e.collapse(x, y, &ok, false) {
                for ti in e.tris_of(x) {
                    fl[ti as usize] = true;
                }
                e.collapse(x, y, &ok, true);
                for ti in e.tris_of(y) {
                    fl[ti as usize] = true;
                }
                touched.insert(x);
                touched.insert(y);
                done += 1;
                break;
            }
        }
    }
    let alive = e.alive.clone();
    let (nt, ns) = e.finish();
    *t = nt;
    *src = ns;
    *only = fl.into_iter().zip(alive).filter(|(_, a)| *a).map(|(f, _)| f).collect();
    done
}

/// Move vertices of clashing triangles to a neighbouring grid point when that
/// removes every clash around them without creating new ones.
fn nudge_clashing(v: &mut [P], t: &[[u32; 3]], src: &[[f64; 3]], only: &mut [bool], pairs: &[(u32, u32)]) -> usize {
    let mut vt: Vec<Vec<u32>> = vec![Vec::new(); v.len()];
    for (i, tr) in t.iter().enumerate() {
        for &x in tr {
            vt[x as usize].push(i as u32);
        }
    }
    const M: i64 = 3;
    let bx = |v: &[P], tr: &[u32; 3]| {
        let mut lo = v[tr[0] as usize];
        let mut hi = lo;
        for &i in &tr[1..] {
            for k in 0..3 {
                lo[k] = lo[k].min(v[i as usize][k]);
                hi[k] = hi[k].max(v[i as usize][k]);
            }
        }
        (lo, hi)
    };
    let boxes: Vec<(P, P)> = t
        .iter()
        .map(|tr| {
            let (lo, hi) = bx(v, tr);
            (lo.map(|c| c - M), hi.map(|c| c + M))
        })
        .collect();
    let bvh = crate::bvh::Bvh::build(&boxes);
    let mut cand = Vec::new();
    let star_clashes = |v: &[P], x: u32, cand: &mut Vec<u32>| -> usize {
        let mut n = 0;
        for &ti in &vt[x as usize] {
            let (lo, hi) = bx(v, &t[ti as usize]);
            cand.clear();
            bvh.query(&lo, &hi, cand);
            for &j in cand.iter() {
                if j != ti && crate::selfx::tris_clash(t[ti as usize], t[j as usize], v) {
                    n += 1;
                }
            }
        }
        n
    };
    let mut verts: Vec<u32> = pairs.iter().flat_map(|&(i, j)| t[i as usize].into_iter().chain(t[j as usize])).collect();
    verts.sort_unstable();
    verts.dedup();
    let mut offs: Vec<[i64; 3]> = Vec::new();
    for dx in -1..=1i64 {
        for dy in -1..=1i64 {
            for dz in -1..=1i64 {
                if (dx, dy, dz) != (0, 0, 0) {
                    offs.push([dx, dy, dz]);
                }
            }
        }
    }
    offs.sort_by_key(|o| (o[0].abs() + o[1].abs() + o[2].abs(), *o));
    let mut done = 0;
    for x in verts {
        let before = star_clashes(v, x, &mut cand);
        if before == 0 {
            continue;
        }
        let old = v[x as usize];
        let mut best: Option<(usize, P)> = None;
        for o in &offs {
            let np = [old[0] + o[0], old[1] + o[1], old[2] + o[2]];
            v[x as usize] = np;
            let ok = vt[x as usize].iter().all(|&ti| {
                let tr = t[ti as usize];
                agrees(&nrm(&v[tr[0] as usize], &v[tr[1] as usize], &v[tr[2] as usize]), &src[ti as usize])
            });
            if ok {
                let c = star_clashes(v, x, &mut cand);
                if c < before && best.is_none_or(|b| c < b.0) {
                    best = Some((c, np));
                    if c == 0 {
                        break;
                    }
                }
            }
        }
        match best {
            Some((_, np)) => {
                v[x as usize] = np;
                for &ti in &vt[x as usize] {
                    only[ti as usize] = true;
                }
                done += 1;
            }
            None => v[x as usize] = old,
        }
    }
    done
}
