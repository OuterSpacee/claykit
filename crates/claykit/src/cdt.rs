//! Constrained triangulation of one input triangle, with exact predicates.
//!
//! The triangle's corners, the points on its edges, interior points and
//! constraint segments are all exact points (`HP`). The result is a valid
//! triangulation in which every constraint is a union of edges. A quality pass
//! flips non-constrained edges towards Delaunay using approximate in-circle
//! tests, but only when the exact orientation tests prove the flip valid.

use crate::exact::{cmp_coord, orient2d, HP};
use crate::util::{ekey, map, FxHashMap};
use std::cmp::Ordering;

pub struct LocalResult {
    /// Triangles as global point ids, same orientation as the source triangle.
    pub tris: Vec<[u32; 3]>,
    /// Constrained pieces (global a, global b, context id).
    pub cons: Vec<(u32, u32, u32)>,
}

struct Local<'a> {
    pts: &'a [HP],
    ax: (usize, usize),
    flip: bool,
    lv: Vec<u32>,
    g2l: FxHashMap<u32, u32>,
    tris: Vec<[u32; 3]>,
    alive: Vec<bool>,
    emap: FxHashMap<(u32, u32), u32>,
    vtri: Vec<u32>,
    cons: FxHashMap<(u32, u32), Vec<u32>>,
    last: u32,
}

pub fn triangulate(
    pts: &[HP],
    corners: [u32; 3],
    edge_pts: [&[u32]; 3],
    interior: &[u32],
    cons: &[(u32, u32, u32)],
    ax: (usize, usize),
    flip: bool,
) -> Result<LocalResult, String> {
    let mut l = Local { pts, ax, flip, lv: Vec::new(), g2l: map(), tris: Vec::new(), alive: Vec::new(), emap: map(), vtri: Vec::new(), cons: map(), last: 0 };
    let mut poly = Vec::new();
    for j in 0..3 {
        poly.push(l.local(corners[j]));
        for &p in edge_pts[j] {
            poly.push(l.local(p));
        }
    }
    l.ear_clip(poly)?;
    for &p in interior {
        if l.g2l.contains_key(&p) {
            continue;
        }
        let lp = l.local(p);
        l.insert_point(lp)?;
    }
    for &(a, b, ctx) in cons {
        let (la, lb) = match (l.g2l.get(&a), l.g2l.get(&b)) {
            (Some(&x), Some(&y)) => (x, y),
            _ => return Err("constraint endpoint missing from triangulation".into()),
        };
        l.insert_segment(la, lb, ctx)?;
    }
    l.improve();
    let mut tris = Vec::new();
    for (i, t) in l.tris.iter().enumerate() {
        if l.alive[i] {
            tris.push([l.lv[t[0] as usize], l.lv[t[1] as usize], l.lv[t[2] as usize]]);
        }
    }
    let mut keys: Vec<_> = l.cons.keys().copied().collect();
    keys.sort_unstable();
    let mut out_cons = Vec::new();
    for k in keys {
        for &c in &l.cons[&k] {
            out_cons.push((l.lv[k.0 as usize], l.lv[k.1 as usize], c));
        }
    }
    Ok(LocalResult { tris, cons: out_cons })
}

impl<'a> Local<'a> {
    fn local(&mut self, g: u32) -> u32 {
        if let Some(&l) = self.g2l.get(&g) {
            return l;
        }
        let id = self.lv.len() as u32;
        self.lv.push(g);
        self.g2l.insert(g, id);
        self.vtri.push(u32::MAX);
        id
    }
    #[inline]
    fn p(&self, l: u32) -> &HP {
        &self.pts[self.lv[l as usize] as usize]
    }
    #[inline]
    fn orient(&self, a: u32, b: u32, c: u32) -> i32 {
        let s = orient2d(self.p(a), self.p(b), self.p(c), self.ax.0, self.ax.1);
        if self.flip {
            -s
        } else {
            s
        }
    }
    fn add_tri(&mut self, a: u32, b: u32, c: u32) {
        let id = self.tris.len() as u32;
        self.tris.push([a, b, c]);
        self.alive.push(true);
        self.emap.insert((a, b), id);
        self.emap.insert((b, c), id);
        self.emap.insert((c, a), id);
        self.vtri[a as usize] = id;
        self.vtri[b as usize] = id;
        self.vtri[c as usize] = id;
        self.last = id;
    }
    fn kill(&mut self, t: u32) {
        self.alive[t as usize] = false;
        let [a, b, c] = self.tris[t as usize];
        for e in [(a, b), (b, c), (c, a)] {
            if self.emap.get(&e) == Some(&t) {
                self.emap.remove(&e);
            }
        }
    }
    fn add_cons(&mut self, a: u32, b: u32, ctx: u32) {
        let v = self.cons.entry(ekey(a, b)).or_default();
        if !v.contains(&ctx) {
            v.push(ctx);
        }
    }
    fn is_cons(&self, a: u32, b: u32) -> bool {
        self.cons.contains_key(&ekey(a, b))
    }
    fn in_closed(&self, a: u32, b: u32, c: u32, p: u32) -> bool {
        self.orient(a, b, p) >= 0 && self.orient(b, c, p) >= 0 && self.orient(c, a, p) >= 0
    }

    fn ear_clip(&mut self, mut p: Vec<u32>) -> Result<(), String> {
        while p.len() > 3 {
            let n = p.len();
            let mut found = None;
            for k in 0..n {
                let (a, b, c) = (p[(k + n - 1) % n], p[k], p[(k + 1) % n]);
                if self.orient(a, b, c) <= 0 {
                    continue;
                }
                let ok = p.iter().all(|&v| v == a || v == b || v == c || !self.in_closed(a, b, c, v));
                if ok {
                    found = Some((k, a, b, c));
                    break;
                }
            }
            match found {
                Some((k, a, b, c)) => {
                    self.add_tri(a, b, c);
                    p.remove(k);
                }
                None => return Err("ear clipping found no ear".into()),
            }
        }
        if p.len() == 3 {
            if self.orient(p[0], p[1], p[2]) > 0 {
                self.add_tri(p[0], p[1], p[2]);
            } else {
                return Err("degenerate final ear".into());
            }
        }
        Ok(())
    }

    fn locate(&self, p: u32) -> Option<u32> {
        let mut t = self.last;
        if !self.alive[t as usize] {
            t = self.alive.iter().position(|a| *a)? as u32;
        }
        let mut steps = 0usize;
        'walk: while steps < 4 * self.tris.len() + 16 {
            steps += 1;
            let v = self.tris[t as usize];
            let r = steps % 3;
            for k in 0..3 {
                let j = (k + r) % 3;
                let (a, b) = (v[j], v[(j + 1) % 3]);
                if self.orient(a, b, p) < 0 {
                    match self.emap.get(&(b, a)) {
                        Some(&nt) => {
                            t = nt;
                            continue 'walk;
                        }
                        None => break 'walk,
                    }
                }
            }
            return Some(t);
        }
        // Fallback: exhaustive search.
        (0..self.tris.len() as u32).find(|&t| {
            self.alive[t as usize] && {
                let [a, b, c] = self.tris[t as usize];
                self.in_closed(a, b, c, p)
            }
        })
    }

    fn insert_point(&mut self, p: u32) -> Result<(), String> {
        let t = self.locate(p).ok_or("point outside its triangle")?;
        let v = self.tris[t as usize];
        let o = [self.orient(v[0], v[1], p), self.orient(v[1], v[2], p), self.orient(v[2], v[0], p)];
        let zeros = o.iter().filter(|x| **x == 0).count();
        if zeros == 0 {
            self.kill(t);
            self.add_tri(v[0], v[1], p);
            self.add_tri(v[1], v[2], p);
            self.add_tri(v[2], v[0], p);
            return Ok(());
        }
        if zeros > 1 {
            return Err("duplicate point in triangulation".into());
        }
        let j = o.iter().position(|x| *x == 0).unwrap();
        let (a, b, c) = (v[j], v[(j + 1) % 3], v[(j + 2) % 3]);
        let nb = self.emap.get(&(b, a)).copied();
        self.kill(t);
        self.add_tri(a, p, c);
        self.add_tri(p, b, c);
        if let Some(nt) = nb {
            let w = self.tris[nt as usize];
            let d = w.iter().copied().find(|&x| x != a && x != b).unwrap();
            self.kill(nt);
            self.add_tri(b, p, d);
            self.add_tri(p, a, d);
        }
        if let Some(ctxs) = self.cons.remove(&ekey(a, b)) {
            for c in ctxs {
                self.add_cons(a, p, c);
                self.add_cons(p, b, c);
            }
        }
        Ok(())
    }

    /// Triangles incident to vertex u.
    fn around(&self, u: u32) -> Vec<u32> {
        let mut start = self.vtri[u as usize];
        let ok = start != u32::MAX && self.alive[start as usize] && self.tris[start as usize].contains(&u);
        if !ok {
            match (0..self.tris.len()).find(|&t| self.alive[t] && self.tris[t].contains(&u)) {
                Some(t) => start = t as u32,
                None => return Vec::new(),
            }
        }
        let mut out = vec![start];
        // Rotate one way.
        let mut t = start;
        loop {
            let (_, b) = self.others(t, u);
            match self.emap.get(&(u, b)) {
                Some(&nt) if nt != start => {
                    out.push(nt);
                    t = nt;
                    if out.len() > self.tris.len() {
                        break;
                    }
                }
                Some(_) => return out,
                None => break,
            }
        }
        // Rotate the other way (only reached on a boundary vertex).
        let mut t = start;
        loop {
            let (a, _) = self.others(t, u);
            match self.emap.get(&(a, u)) {
                Some(&nt) if !out.contains(&nt) => {
                    out.push(nt);
                    t = nt;
                }
                _ => break,
            }
        }
        out
    }
    /// For triangle t containing u, the other two vertices (a, b) so that (u, a, b) is CCW.
    fn others(&self, t: u32, u: u32) -> (u32, u32) {
        let v = self.tris[t as usize];
        let i = v.iter().position(|&x| x == u).unwrap();
        (v[(i + 1) % 3], v[(i + 2) % 3])
    }
    /// True if `a` (collinear with u and v) lies in the direction of v from u.
    fn toward(&self, u: u32, a: u32, v: u32) -> bool {
        for k in [self.ax.0, self.ax.1] {
            let dv = cmp_coord(self.p(v), self.p(u), k);
            if dv != Ordering::Equal {
                return cmp_coord(self.p(a), self.p(u), k) == dv;
            }
        }
        false
    }

    fn insert_segment(&mut self, u0: u32, v0: u32, ctx: u32) -> Result<(), String> {
        let mut stack = vec![(u0, v0)];
        let mut guard = 0;
        while let Some((u, v)) = stack.pop() {
            guard += 1;
            if guard > 100_000 {
                return Err("constraint insertion did not terminate".into());
            }
            if u == v {
                continue;
            }
            if self.emap.contains_key(&(u, v)) || self.emap.contains_key(&(v, u)) {
                self.add_cons(u, v, ctx);
                continue;
            }
            let mut start = None;
            let mut collinear = false;
            for t in self.around(u) {
                let (a, b) = self.others(t, u);
                let oa = self.orient(u, a, v);
                let ob = self.orient(u, b, v);
                if oa == 0 && self.toward(u, a, v) {
                    self.add_cons(u, a, ctx);
                    stack.push((a, v));
                    collinear = true;
                    break;
                }
                if ob == 0 && self.toward(u, b, v) {
                    self.add_cons(u, b, ctx);
                    stack.push((b, v));
                    collinear = true;
                    break;
                }
                if oa > 0 && ob < 0 {
                    start = Some((t, a, b));
                    break;
                }
            }
            if collinear {
                continue;
            }
            let (t0, a0, b0) = start.ok_or("constraint leaves its triangle")?;
            let mut dead = vec![t0];
            let mut right = vec![a0];
            let mut left = vec![b0];
            let (mut ea, mut eb) = (a0, b0);
            let end;
            loop {
                if self.is_cons(ea, eb) {
                    return Err("intersection curves cross inside a triangle (an operand may self-intersect)".into());
                }
                let nt = *self.emap.get(&(eb, ea)).ok_or("constraint crosses the triangle boundary")?;
                let w = self.tris[nt as usize].iter().copied().find(|&x| x != ea && x != eb).unwrap();
                dead.push(nt);
                if w == v {
                    end = v;
                    break;
                }
                let o = self.orient(u, v, w);
                if o == 0 {
                    end = w;
                    break;
                }
                if o > 0 {
                    left.push(w);
                    eb = w;
                } else {
                    right.push(w);
                    ea = w;
                }
            }
            for t in dead {
                self.kill(t);
            }
            let mut rp = vec![u];
            rp.extend_from_slice(&right);
            rp.push(end);
            let mut lp = vec![end];
            lp.extend(left.iter().rev());
            lp.push(u);
            self.ear_clip(rp)?;
            self.ear_clip(lp)?;
            self.add_cons(u, end, ctx);
            if end != v {
                stack.push((end, v));
            }
        }
        Ok(())
    }

    /// Lawson flips towards Delaunay (approximate in-circle, exact validity).
    fn improve(&mut self) {
        let n = self.tris.len();
        if n < 2 {
            return;
        }
        let ap: Vec<[f64; 2]> = self
            .lv
            .iter()
            .map(|&g| {
                let a = self.pts[g as usize].approx();
                [a[self.ax.0], a[self.ax.1]]
            })
            .collect();
        let mut queue: Vec<(u32, u32)> = Vec::new();
        for (i, t) in self.tris.iter().enumerate() {
            if self.alive[i] {
                for j in 0..3 {
                    queue.push((t[j], t[(j + 1) % 3]));
                }
            }
        }
        let mut budget = 20 * queue.len() + 100;
        while let Some((a, b)) = queue.pop() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            if self.is_cons(a, b) {
                continue;
            }
            let (t1, t2) = match (self.emap.get(&(a, b)), self.emap.get(&(b, a))) {
                (Some(&x), Some(&y)) => (x, y),
                _ => continue,
            };
            let c = self.tris[t1 as usize].iter().copied().find(|&x| x != a && x != b).unwrap();
            let d = self.tris[t2 as usize].iter().copied().find(|&x| x != a && x != b).unwrap();
            // In-circle of d against (a, b, c) (CCW), approximate with a relative threshold.
            let (pa, pb, pc, pd) = (ap[a as usize], ap[b as usize], ap[c as usize], ap[d as usize]);
            let (v, scale) = incircle(pa, pb, pc, pd);
            let v = if self.flip { -v } else { v };
            if v <= 1e-9 * scale {
                continue;
            }
            // Exact validity: the quad (a, d, b, c) must be strictly convex at a and b.
            if self.orient(c, d, b) <= 0 || self.orient(d, c, a) <= 0 {
                continue;
            }
            if self.emap.contains_key(&(c, d)) || self.emap.contains_key(&(d, c)) {
                continue;
            }
            self.kill(t1);
            self.kill(t2);
            self.add_tri(c, a, d);
            self.add_tri(d, b, c);
            queue.push((a, d));
            queue.push((d, b));
            queue.push((b, c));
            queue.push((c, a));
        }
    }
}

fn incircle(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> (f64, f64) {
    let (adx, ady) = (a[0] - d[0], a[1] - d[1]);
    let (bdx, bdy) = (b[0] - d[0], b[1] - d[1]);
    let (cdx, cdy) = (c[0] - d[0], c[1] - d[1]);
    let ad = adx * adx + ady * ady;
    let bd = bdx * bdx + bdy * bdy;
    let cd = cdx * cdx + cdy * cdy;
    let v = adx * (bdy * cd - bd * cdy) - ady * (bdx * cd - bd * cdx) + ad * (bdx * cdy - bdy * cdx);
    (v, (ad + bd + cd) * (ad + bd + cd))
}
