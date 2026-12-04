//! Implicit (signed distance) shapes and a manifold-guaranteeing mesher.
//!
//! Fields are negative inside. `Field::mesh` samples the field on a regular
//! grid and extracts the zero level set with marching tetrahedra on the Kuhn
//! (6 tetrahedra per cube) subdivision. Because every grid point gets a
//! strict inside/outside label and neighbouring cubes share the same
//! tetrahedral faces, the extracted surface is always a closed, consistently
//! oriented 2-manifold.

use crate::math::{add, cross, dot, len, m, normalize, scale, sub, Bbox, Xform, V3};
use crate::mesh::Mesh;
use crate::util::{map_cap, FxHashMap};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Node {
    Sphere(f64),
    Ellipsoid(V3),
    Capsule(V3, V3, f64),
    /// Polyline with a radius at every point (round joints).
    Tube(Vec<V3>, Vec<f64>),
    /// Box with half-extents and corner rounding radius.
    RoundBox(V3, f64),
    /// Capped cylinder along z, centred: radius, half height.
    Cylinder(f64, f64),
    Torus(f64, f64),
    /// Signed distance to a closed triangle mesh.
    Mesh(Rc<MeshDist>),
    /// Child evaluated in a transformed frame. Stores the inverse transform
    /// and the smallest scale factor (distance correction).
    Xf(Xform, f64, Rc<Field>),
    /// Smooth union with blend radius k.
    Blend(f64, Vec<Rc<Field>>),
    Union(Vec<Rc<Field>>),
    /// a minus b, smooth radius k (0 = sharp).
    Sub(f64, Rc<Field>, Rc<Field>),
    Inter(f64, Rc<Field>, Rc<Field>),
    /// Hollow: |d| - t/2 shifted inward so the outer surface stays.
    Shell(f64, Rc<Field>),
    /// Grow (positive) or shrink the surface.
    Offset(f64, Rc<Field>),
    /// Inside of a wall of thickness t, optionally extended through one side:
    /// (axis, direction, position where the extension starts).
    Cavity(f64, Option<(usize, f64, f64)>, Rc<Field>),
}

#[derive(Clone, Debug)]
pub struct Field {
    pub node: Node,
    /// Conservative bounds of the inside region.
    pub bbox: Bbox,
}

fn bb(lo: V3, hi: V3) -> Bbox {
    Bbox { min: lo, max: hi }
}

fn smin(a: f64, b: f64, k: f64) -> f64 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn smax(a: f64, b: f64, k: f64) -> f64 {
    -smin(-a, -b, k)
}

impl Field {
    pub fn sphere(r: f64) -> Field {
        Field { node: Node::Sphere(r), bbox: bb([-r; 3], [r; 3]) }
    }
    pub fn ellipsoid(r: V3) -> Field {
        Field { node: Node::Ellipsoid(r), bbox: bb(scale(r, -1.0), r) }
    }
    pub fn capsule(a: V3, b: V3, r: f64) -> Field {
        let mut bx = Bbox::empty();
        bx.add(a);
        bx.add(b);
        Field { node: Node::Capsule(a, b, r), bbox: bb(sub(bx.min, [r; 3]), add(bx.max, [r; 3])) }
    }
    pub fn tube(pts: Vec<V3>, radii: Vec<f64>) -> Field {
        let mut bx = Bbox::empty();
        let rmax = radii.iter().cloned().fold(0.0, f64::max);
        for p in &pts {
            bx.add(*p);
        }
        Field { node: Node::Tube(pts, radii), bbox: bb(sub(bx.min, [rmax; 3]), add(bx.max, [rmax; 3])) }
    }
    pub fn round_box(half: V3, r: f64) -> Field {
        Field { node: Node::RoundBox(half, r), bbox: bb(scale(half, -1.0), half) }
    }
    pub fn cylinder(r: f64, half_h: f64) -> Field {
        Field { node: Node::Cylinder(r, half_h), bbox: bb([-r, -r, -half_h], [r, r, half_h]) }
    }
    pub fn torus(major: f64, minor: f64) -> Field {
        let o = major + minor;
        Field { node: Node::Torus(major, minor), bbox: bb([-o, -o, -minor], [o, o, minor]) }
    }
    pub fn from_mesh(mesh: &Mesh) -> Field {
        let d = MeshDist::new(mesh);
        let bbox = mesh.bbox();
        Field { node: Node::Mesh(Rc::new(d)), bbox }
    }
    pub fn transformed(self: &Rc<Self>, x: &Xform) -> Field {
        // Bounds: transform the 8 corners.
        let mut bx = Bbox::empty();
        let (lo, hi) = (self.bbox.min, self.bbox.max);
        for i in 0..8 {
            let c = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
            bx.add(x.point(c));
        }
        let inv = x.inverse();
        // Smallest singular value bound: min column length of the linear part.
        let s = (0..3).map(|c| len(x.vector([(c == 0) as u8 as f64, (c == 1) as u8 as f64, (c == 2) as u8 as f64]))).fold(f64::INFINITY, f64::min);
        Field { node: Node::Xf(inv, s, self.clone()), bbox: bx }
    }
    pub fn blend(k: f64, items: Vec<Rc<Field>>) -> Field {
        let mut bx = Bbox::empty();
        for f in &items {
            bx = bx.union(&f.bbox);
        }
        let g = k * 0.25;
        Field { node: Node::Blend(k, items), bbox: bb(sub(bx.min, [g; 3]), add(bx.max, [g; 3])) }
    }
    pub fn union(items: Vec<Rc<Field>>) -> Field {
        let mut bx = Bbox::empty();
        for f in &items {
            bx = bx.union(&f.bbox);
        }
        Field { node: Node::Union(items), bbox: bx }
    }
    pub fn subtract(a: Rc<Field>, b: Rc<Field>, k: f64) -> Field {
        let bbox = a.bbox;
        Field { node: Node::Sub(k, a, b), bbox }
    }
    pub fn intersect(a: Rc<Field>, b: Rc<Field>, k: f64) -> Field {
        let lo = crate::math::vmax(a.bbox.min, b.bbox.min);
        let hi = crate::math::vmin(a.bbox.max, b.bbox.max);
        Field { node: Node::Inter(k, a, b), bbox: bb(lo, hi) }
    }
    pub fn shell(t: f64, a: Rc<Field>) -> Field {
        let bbox = a.bbox;
        Field { node: Node::Shell(t, a), bbox }
    }
    pub fn cavity(a: Rc<Field>, t: f64, open: Option<(usize, f64, f64)>) -> Field {
        let mut lo = add(a.bbox.min, [t; 3]);
        let mut hi = sub(a.bbox.max, [t; 3]);
        if let Some((ax, s, _)) = open {
            if s > 0.0 {
                hi[ax] = a.bbox.max[ax] + 2.0 * t;
            } else {
                lo[ax] = a.bbox.min[ax] - 2.0 * t;
            }
        }
        let bbox = if (0..3).all(|k| lo[k] < hi[k]) { bb(lo, hi) } else { Bbox::empty() };
        Field { node: Node::Cavity(t, open, a), bbox }
    }
    pub fn offset(d: f64, a: Rc<Field>) -> Field {
        let g = d.max(0.0);
        let bbox = bb(sub(a.bbox.min, [g; 3]), add(a.bbox.max, [g; 3]));
        Field { node: Node::Offset(d, a), bbox }
    }

    /// Signed distance (or a bound of it) at p.
    pub fn eval(&self, p: V3) -> f64 {
        match &self.node {
            Node::Sphere(r) => len(p) - r,
            Node::Ellipsoid(r) => {
                let k0 = len([p[0] / r[0], p[1] / r[1], p[2] / r[2]]);
                let k1 = len([p[0] / (r[0] * r[0]), p[1] / (r[1] * r[1]), p[2] / (r[2] * r[2])]);
                if k1 == 0.0 {
                    -r[0].min(r[1]).min(r[2])
                } else {
                    k0 * (k0 - 1.0) / k1
                }
            }
            Node::Capsule(a, b, r) => seg_dist(p, *a, *b) - r,
            Node::Tube(pts, rs) => {
                let mut d = f64::INFINITY;
                if pts.len() == 1 {
                    return len(sub(p, pts[0])) - rs[0];
                }
                for i in 0..pts.len() - 1 {
                    let (a, b) = (pts[i], pts[i + 1]);
                    let ab = sub(b, a);
                    let l2 = dot(ab, ab);
                    let t = if l2 > 0.0 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    let r = rs[i] + (rs[i + 1] - rs[i]) * t;
                    d = d.min(len(sub(p, add(a, scale(ab, t)))) - r);
                }
                d
            }
            Node::RoundBox(h, r) => {
                let q = [p[0].abs() - h[0] + r, p[1].abs() - h[1] + r, p[2].abs() - h[2] + r];
                len([q[0].max(0.0), q[1].max(0.0), q[2].max(0.0)]) + q[0].max(q[1]).max(q[2]).min(0.0) - r
            }
            Node::Cylinder(r, hh) => {
                let d0 = m::hypot(p[0], p[1]) - r;
                let d1 = p[2].abs() - hh;
                m::hypot(d0.max(0.0), d1.max(0.0)) + d0.max(d1).min(0.0)
            }
            Node::Torus(a, b) => m::hypot(m::hypot(p[0], p[1]) - a, p[2]) - b,
            Node::Mesh(md) => md.signed_distance(p),
            Node::Xf(inv, s, c) => c.eval(inv.point(p)) * s,
            Node::Blend(k, items) => {
                let mut d = f64::INFINITY;
                for f in items {
                    // Children far away cannot change the blended value.
                    let lo = f.bbox.min;
                    let hi = f.bbox.max;
                    let mut out = 0.0f64;
                    for i in 0..3 {
                        let e = (lo[i] - p[i]).max(p[i] - hi[i]).max(0.0);
                        out = out.max(e);
                    }
                    if out > d + k {
                        continue;
                    }
                    d = smin(d, f.eval(p), *k);
                }
                d
            }
            Node::Union(items) => items.iter().map(|f| f.eval(p)).fold(f64::INFINITY, f64::min),
            Node::Sub(k, a, b) => smax(a.eval(p), -b.eval(p), *k),
            Node::Inter(k, a, b) => smax(a.eval(p), b.eval(p), *k),
            Node::Shell(t, a) => {
                let d = a.eval(p);
                // Keep the band -t <= d <= 0.
                d.max(-d - t)
            }
            Node::Offset(dd, a) => a.eval(p) - dd,
            Node::Cavity(t, open, a) => {
                let mut q = p;
                if let Some((ax, s, cut)) = open {
                    q[*ax] = if *s > 0.0 { q[*ax].min(*cut) } else { q[*ax].max(*cut) };
                }
                a.eval(q) + t
            }
        }
    }

    /// Mesh the zero level set with cell size `res`.
    pub fn mesh(&self, res: f64) -> Result<Mesh, String> {
        if self.bbox.is_empty() {
            return Ok(Mesh::new());
        }
        if !(res > 0.0) || !res.is_finite() {
            return Err("resolution must be a positive number".into());
        }
        let size = self.bbox.size();
        let n = |s: f64| (m::ceil(s / res) as i64 + 4).max(4);
        let (nx, ny, nz) = (n(size[0]), n(size[1]), n(size[2]));
        let cells = nx as f64 * ny as f64 * nz as f64;
        if cells > 6.0e7 {
            return Err(format!("resolution {} is too fine for this shape ({} x {} x {} grid); use a larger value", res, nx, ny, nz));
        }
        // Centre the grid on the bounds so meshes do not shift.
        let c = self.bbox.center();
        let org = [c[0] - (nx - 1) as f64 * res * 0.5, c[1] - (ny - 1) as f64 * res * 0.5, c[2] - (nz - 1) as f64 * res * 0.5];
        let (ux, uy, uz) = (nx as usize, ny as usize, nz as usize);
        let idx = |i: usize, j: usize, k: usize| i + ux * (j + uy * k);
        let mut val = vec![0f64; ux * uy * uz];
        for k in 0..uz {
            for j in 0..uy {
                for i in 0..ux {
                    let p = [org[0] + i as f64 * res, org[1] + j as f64 * res, org[2] + k as f64 * res];
                    let border = i == 0 || j == 0 || k == 0 || i == ux - 1 || j == uy - 1 || k == uz - 1;
                    let v = self.eval(p);
                    // The border is forced outside so the surface is closed.
                    val[idx(i, j, k)] = if border { v.max(res * 0.5) } else { v };
                }
            }
        }
        let pos_of = |g: usize| -> V3 {
            let i = g % ux;
            let j = (g / ux) % uy;
            let k = g / (ux * uy);
            [org[0] + i as f64 * res, org[1] + j as f64 * res, org[2] + k as f64 * res]
        };
        let inside = |v: f64| v < 0.0;
        let mut verts: Vec<V3> = Vec::new();
        let mut emap: FxHashMap<(u32, u32), u32> = map_cap(1024);
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut edge_vertex = |a: usize, b: usize, verts: &mut Vec<V3>| -> u32 {
            let key = if a < b { (a as u32, b as u32) } else { (b as u32, a as u32) };
            if let Some(&v) = emap.get(&key) {
                return v;
            }
            let (va, vb) = (val[key.0 as usize], val[key.1 as usize]);
            let t = (va / (va - vb)).clamp(0.02, 0.98);
            let p = crate::math::lerp(pos_of(key.0 as usize), pos_of(key.1 as usize), t);
            verts.push(p);
            emap.insert(key, (verts.len() - 1) as u32);
            (verts.len() - 1) as u32
        };
        const PERM: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
        let step = [1usize, ux, ux * uy];
        for k in 0..uz - 1 {
            for j in 0..uy - 1 {
                for i in 0..ux - 1 {
                    let g0 = idx(i, j, k);
                    // Skip cubes with all corners on one side.
                    let mut any_in = false;
                    let mut any_out = false;
                    for c in 0..8 {
                        let g = g0 + if c & 1 != 0 { step[0] } else { 0 } + if c & 2 != 0 { step[1] } else { 0 } + if c & 4 != 0 { step[2] } else { 0 };
                        if inside(val[g]) {
                            any_in = true;
                        } else {
                            any_out = true;
                        }
                    }
                    if !(any_in && any_out) {
                        continue;
                    }
                    for pm in PERM {
                        let g1 = g0 + step[pm[0]];
                        let g2 = g1 + step[pm[1]];
                        let g3 = g2 + step[pm[2]];
                        let tet = [g0, g1, g2, g3];
                        let ins: Vec<usize> = tet.iter().copied().filter(|&g| inside(val[g])).collect();
                        let outs: Vec<usize> = tet.iter().copied().filter(|&g| !inside(val[g])).collect();
                        let mut add_tri = |a: u32, b: u32, c: u32, verts: &Vec<V3>| {
                            let (pa, pb, pc) = (verts[a as usize], verts[b as usize], verts[c as usize]);
                            let nrm = cross(sub(pb, pa), sub(pc, pa));
                            let ci = ins.iter().fold([0.0; 3], |s, &g| add(s, pos_of(g)));
                            let co = outs.iter().fold([0.0; 3], |s, &g| add(s, pos_of(g)));
                            let dir = sub(scale(co, 1.0 / outs.len() as f64), scale(ci, 1.0 / ins.len() as f64));
                            if dot(nrm, dir) >= 0.0 {
                                tris.push([a, b, c]);
                            } else {
                                tris.push([a, c, b]);
                            }
                        };
                        match ins.len() {
                            1 | 3 => {
                                let (lone, others) = if ins.len() == 1 { (ins[0], outs.clone()) } else { (outs[0], ins.clone()) };
                                let a = edge_vertex(lone, others[0], &mut verts);
                                let b = edge_vertex(lone, others[1], &mut verts);
                                let c = edge_vertex(lone, others[2], &mut verts);
                                add_tri(a, b, c, &verts);
                            }
                            2 => {
                                let (i0, i1, o0, o1) = (ins[0], ins[1], outs[0], outs[1]);
                                let a = edge_vertex(i0, o0, &mut verts);
                                let b = edge_vertex(i0, o1, &mut verts);
                                let c = edge_vertex(i1, o1, &mut verts);
                                let d = edge_vertex(i1, o0, &mut verts);
                                add_tri(a, b, c, &verts);
                                add_tri(a, c, d, &verts);
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        let mut mesh = Mesh { pos: verts, tri: tris };
        self.relax(&mut mesh, res);
        Ok(mesh)
    }

    /// Improve triangle shapes: move vertices towards the centre of their
    /// neighbours, then back onto the surface along the field gradient. The
    /// connectivity never changes, moves are capped at a third of a cell and
    /// a move that would flip a triangle is undone.
    fn relax(&self, mesh: &mut Mesh, res: f64) {
        let nv = mesh.pos.len();
        if nv == 0 {
            return;
        }
        // Neighbour lists (CSR).
        let mut deg = vec![0u32; nv + 1];
        for t in &mesh.tri {
            for &v in t {
                deg[v as usize + 1] += 2;
            }
        }
        for i in 0..nv {
            deg[i + 1] += deg[i];
        }
        let mut fill = deg.clone();
        let mut nb = vec![0u32; deg[nv] as usize];
        for t in &mesh.tri {
            for k in 0..3 {
                let v = t[k] as usize;
                nb[fill[v] as usize] = t[(k + 1) % 3];
                nb[fill[v] as usize + 1] = t[(k + 2) % 3];
                fill[v] += 2;
            }
        }
        let orig = mesh.pos.clone();
        let h = res * 0.05;
        let project = |p: V3| -> V3 {
            let f0 = self.eval(p);
            let g = [(self.eval([p[0] + h, p[1], p[2]]) - f0) / h, (self.eval([p[0], p[1] + h, p[2]]) - f0) / h, (self.eval([p[0], p[1], p[2] + h]) - f0) / h];
            let gg = dot(g, g);
            if !(gg > 1e-12) {
                return p;
            }
            sub(p, scale(g, f0 / gg))
        };
        let tri_n = |pos: &[V3], t: &[u32; 3]| {
            let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
            cross(sub(b, a), sub(c, a))
        };
        let cap = res / 3.0;
        for _ in 0..2 {
            let cur = mesh.pos.clone();
            let mut next = cur.clone();
            for v in 0..nv {
                let ns = &nb[deg[v] as usize..deg[v + 1] as usize];
                if ns.is_empty() {
                    continue;
                }
                let mut c = [0.0; 3];
                for &u in ns {
                    c = add(c, cur[u as usize]);
                }
                c = scale(c, 1.0 / ns.len() as f64);
                let mut p = project(crate::math::lerp(cur[v], c, 0.5));
                let d = sub(p, orig[v]);
                let l = crate::math::len(d);
                if !(l <= cap) {
                    if !l.is_finite() {
                        continue;
                    }
                    p = add(orig[v], scale(d, cap / l));
                }
                next[v] = p;
            }
            // Undo moves that flip or squash a neighbouring triangle.
            let mut keep = vec![true; nv];
            for t in &mesh.tri {
                let before = tri_n(&cur, t);
                let after = tri_n(&next, t);
                if dot(before, after) <= 0.0 || crate::math::len(after) < 1e-12 * res * res {
                    for &v in t {
                        keep[v as usize] = false;
                    }
                }
            }
            for v in 0..nv {
                if keep[v] {
                    mesh.pos[v] = next[v];
                } else {
                    mesh.pos[v] = cur[v];
                }
            }
            // A reverted vertex can make a kept neighbour's triangle flip:
            // check again and revert those triangles' vertices too.
            loop {
                let mut changed = false;
                for t in &mesh.tri {
                    let before = tri_n(&cur, t);
                    let after = tri_n(&mesh.pos, t);
                    if dot(before, after) <= 0.0 {
                        for &v in t {
                            if mesh.pos[v as usize] != cur[v as usize] {
                                mesh.pos[v as usize] = cur[v as usize];
                                changed = true;
                            }
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        }
    }
}

fn seg_dist(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    len(sub(p, add(a, scale(ab, t))))
}

/// Signed distance to a closed mesh using angle-weighted pseudo-normals for
/// the sign (exact for closed, consistently oriented meshes).
#[derive(Debug)]
pub struct MeshDist {
    pos: Vec<V3>,
    tri: Vec<[u32; 3]>,
    fnrm: Vec<V3>,
    vnrm: Vec<V3>,
    enrm: FxHashMap<(u32, u32), V3>,
    nodes: Vec<BNode>,
    order: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
struct BNode {
    lo: V3,
    hi: V3,
    /// Leaf: start, count; inner: left child index, 0.
    a: u32,
    n: u32,
}

impl MeshDist {
    pub fn new(mesh: &Mesh) -> MeshDist {
        let pos = mesh.pos.clone();
        let tri = mesh.tri.clone();
        let mut fnrm = Vec::with_capacity(tri.len());
        let mut vnrm = vec![[0.0; 3]; pos.len()];
        let mut enrm: FxHashMap<(u32, u32), V3> = map_cap(tri.len() * 2);
        for t in &tri {
            let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
            let n = normalize(cross(sub(b, a), sub(c, a)));
            fnrm.push(n);
            for k in 0..3 {
                let p = pos[t[k] as usize];
                let e1 = normalize(sub(pos[t[(k + 1) % 3] as usize], p));
                let e2 = normalize(sub(pos[t[(k + 2) % 3] as usize], p));
                let ang = m::acos(dot(e1, e2).clamp(-1.0, 1.0));
                vnrm[t[k] as usize] = add(vnrm[t[k] as usize], scale(n, ang));
                let (u, v) = (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3]));
                let e = enrm.entry((u, v)).or_insert([0.0; 3]);
                *e = add(*e, n);
            }
        }
        let mut md = MeshDist { pos, tri, fnrm, vnrm, enrm, nodes: Vec::new(), order: Vec::new() };
        md.build();
        md
    }
    /// The mesh this distance function was built from.
    pub fn mesh(&self) -> Mesh {
        Mesh { pos: self.pos.clone(), tri: self.tri.clone() }
    }
    fn tri_box(&self, t: u32) -> (V3, V3) {
        let tr = self.tri[t as usize];
        let mut lo = self.pos[tr[0] as usize];
        let mut hi = lo;
        for &i in &tr[1..] {
            lo = crate::math::vmin(lo, self.pos[i as usize]);
            hi = crate::math::vmax(hi, self.pos[i as usize]);
        }
        (lo, hi)
    }
    fn build(&mut self) {
        self.order = (0..self.tri.len() as u32).collect();
        if self.tri.is_empty() {
            return;
        }
        let cent: Vec<V3> = (0..self.tri.len() as u32)
            .map(|t| {
                let (lo, hi) = self.tri_box(t);
                scale(add(lo, hi), 0.5)
            })
            .collect();
        let mut stack = vec![(0usize, self.tri.len(), usize::MAX)];
        while let Some((s, e, parent)) = stack.pop() {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for &t in &self.order[s..e] {
                let (a, b) = self.tri_box(t);
                lo = crate::math::vmin(lo, a);
                hi = crate::math::vmax(hi, b);
            }
            let id = self.nodes.len();
            if parent != usize::MAX {
                // Left child is created first and stored as parent + 1;
                // the right child index is kept in `a` of the parent.
                if self.nodes[parent].n == 0 && self.nodes[parent].a == 0 {
                    self.nodes[parent].a = id as u32;
                }
            }
            if e - s <= 4 {
                self.nodes.push(BNode { lo, hi, a: s as u32, n: (e - s) as u32 });
                continue;
            }
            let size = sub(hi, lo);
            let ax = if size[0] >= size[1] && size[0] >= size[2] {
                0
            } else if size[1] >= size[2] {
                1
            } else {
                2
            };
            let mid = (s + e) / 2;
            self.order[s..e].sort_by(|&a, &b| cent[a as usize][ax].partial_cmp(&cent[b as usize][ax]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
            self.nodes.push(BNode { lo, hi, a: 0, n: 0 });
            // Push right first so left is built next (id + 1).
            stack.push((mid, e, id));
            stack.push((s, mid, usize::MAX));
        }
    }

    fn closest_on_tri(&self, p: V3, t: u32) -> (f64, V3, u8, u8) {
        // Returns squared distance, closest point, feature (0 face, 1 edge, 2 vertex), index.
        let tr = self.tri[t as usize];
        let (a, b, c) = (self.pos[tr[0] as usize], self.pos[tr[1] as usize], self.pos[tr[2] as usize]);
        let ab = sub(b, a);
        let ac = sub(c, a);
        let ap = sub(p, a);
        let d1 = dot(ab, ap);
        let d2 = dot(ac, ap);
        if d1 <= 0.0 && d2 <= 0.0 {
            return (dot(ap, ap), a, 2, 0);
        }
        let bp = sub(p, b);
        let d3 = dot(ab, bp);
        let d4 = dot(ac, bp);
        if d3 >= 0.0 && d4 <= d3 {
            return (dot(bp, bp), b, 2, 1);
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            let v = d1 / (d1 - d3);
            let q = add(a, scale(ab, v));
            let d = sub(p, q);
            return (dot(d, d), q, 1, 0);
        }
        let cp = sub(p, c);
        let d5 = dot(ab, cp);
        let d6 = dot(ac, cp);
        if d6 >= 0.0 && d5 <= d6 {
            return (dot(cp, cp), c, 2, 2);
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            let w = d2 / (d2 - d6);
            let q = add(a, scale(ac, w));
            let d = sub(p, q);
            return (dot(d, d), q, 1, 2);
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            let q = add(b, scale(sub(c, b), w));
            let d = sub(p, q);
            return (dot(d, d), q, 1, 1);
        }
        let denom = 1.0 / (va + vb + vc);
        let v = vb * denom;
        let w = vc * denom;
        let q = add(a, add(scale(ab, v), scale(ac, w)));
        let d = sub(p, q);
        (dot(d, d), q, 0, 0)
    }

    pub fn signed_distance(&self, p: V3) -> f64 {
        if self.nodes.is_empty() {
            return f64::INFINITY;
        }
        let mut best = (f64::INFINITY, [0.0; 3], 0u8, 0u8, 0u32);
        let box_d2 = |ni: usize| {
            let nd = &self.nodes[ni];
            let mut d2 = 0.0;
            for k in 0..3 {
                let e = (nd.lo[k] - p[k]).max(p[k] - nd.hi[k]).max(0.0);
                d2 += e * e;
            }
            d2
        };
        // Depth-first, nearer child first, so far boxes are pruned early.
        let mut stack: [(usize, f64); 64] = [(0, 0.0); 64];
        let mut top = 1;
        stack[0] = (0, box_d2(0));
        while top > 0 {
            top -= 1;
            let (ni, d2) = stack[top];
            if d2 >= best.0 {
                continue;
            }
            let nd = self.nodes[ni];
            if nd.n > 0 {
                for &t in &self.order[nd.a as usize..(nd.a + nd.n) as usize] {
                    let (d, q, f, i) = self.closest_on_tri(p, t);
                    if d < best.0 {
                        best = (d, q, f, i, t);
                    }
                }
            } else if top + 2 <= stack.len() {
                let (a, b) = (nd.a as usize, ni + 1);
                let (da, db) = (box_d2(a), box_d2(b));
                if da <= db {
                    stack[top] = (b, db);
                    stack[top + 1] = (a, da);
                } else {
                    stack[top] = (a, da);
                    stack[top + 1] = (b, db);
                }
                top += 2;
            } else {
                // Deeper than the fixed stack: scan this subtree's triangles.
                for &t in &self.order[..] {
                    let (d, q, f, i) = self.closest_on_tri(p, t);
                    if d < best.0 {
                        best = (d, q, f, i, t);
                    }
                }
                break;
            }
        }
        let (d2, q, feat, i, t) = best;
        let tr = self.tri[t as usize];
        let n = match feat {
            0 => self.fnrm[t as usize],
            1 => {
                let (u, v) = (tr[i as usize], tr[(i as usize + 1) % 3]);
                self.enrm.get(&(u.min(v), u.max(v))).copied().unwrap_or(self.fnrm[t as usize])
            }
            _ => self.vnrm[tr[i as usize] as usize],
        };
        let d = m::sqrt(d2);
        if dot(sub(p, q), n) < 0.0 {
            -d
        } else {
            d
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sphere_mesh_is_closed() {
        let f = Field::sphere(1.0);
        let m = f.mesh(0.1).unwrap();
        let r = m.report();
        assert!(r.is_solid(), "{}", r.problems());
        let v = m.volume();
        assert!((v - 4.18879).abs() < 0.05, "{}", v);
    }
    #[test]
    fn mesh_distance_sign() {
        let b = crate::prim::cuboid(2.0, 2.0, 2.0);
        let d = MeshDist::new(&b);
        assert!((d.signed_distance([0.0, 0.0, 0.0]) + 1.0).abs() < 1e-9);
        assert!((d.signed_distance([3.0, 0.0, 0.0]) - 2.0).abs() < 1e-9);
        assert!((d.signed_distance([2.0, 2.0, 0.0]) - std::f64::consts::SQRT_2).abs() < 1e-9);
    }
}
