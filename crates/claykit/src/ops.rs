//! Modeling operations on meshes: edge chamfer/fillet, shell, sweep, loft,
//! decimation, repair, clearance and cross-sections.

use crate::boolean::{boolean, union_all, BoolOp};
use crate::bvh::Bvh;
use crate::math::{add, cross, dot, len, m, normalize, scale, sub, Bbox, V3};
use crate::mesh::Mesh;
use crate::poly2d::{self, P2};
use crate::sdf::Field;
use crate::util::{ekey, fmt_num, map, map_cap, FxHashMap};
use std::rc::Rc;

// ------------------------------------------------------------ features

/// A planar region of the surface (maximal set of coplanar triangles).
pub struct Face {
    pub tris: Vec<u32>,
    pub normal: V3,
    pub point: V3,
}

/// Mesh feature analysis: planar faces and sharp edges between them.
pub struct Features {
    pub faces: Vec<Face>,
    pub face_of: Vec<u32>,
    /// Edge (min, max) -> the two triangles using it (in a closed manifold).
    pub edge_tris: FxHashMap<(u32, u32), [u32; 2]>,
}

/// An edge between two different faces.
#[derive(Clone, Debug)]
pub struct FEdge {
    pub a: u32,
    pub b: u32,
    /// Face on the left of a->b (whose triangle contains a->b).
    pub f_left: u32,
    pub f_right: u32,
    /// Dihedral turn angle in degrees (0 = flat); positive when convex.
    pub angle: f64,
}

pub fn features(mesh: &Mesh) -> Result<Features, String> {
    features_tol(mesh, mesh.bbox().diag().max(1e-300) * 1e-7, 0.999)
}

/// Like [`features`], with the coplanarity tolerance as a distance and the
/// minimum cosine between triangle normals.
pub fn features_tol(mesh: &Mesh, tol: f64, min_cos: f64) -> Result<Features, String> {
    let r = mesh.report();
    if !r.is_solid() {
        return Err(format!("the solid is not a closed manifold ({})", r.problems()));
    }
    let nt = mesh.tri.len();
    let mut edge_tris: FxHashMap<(u32, u32), [u32; 2]> = map_cap(nt * 2);
    for (i, t) in mesh.tri.iter().enumerate() {
        for k in 0..3 {
            let e = ekey(t[k], t[(k + 1) % 3]);
            edge_tris.entry(e).and_modify(|x| x[1] = i as u32).or_insert([i as u32, u32::MAX]);
        }
    }
    let nrm: Vec<V3> = mesh.tri.iter().map(|t| mesh.tri_normal(t)).collect();
    let area: Vec<f64> = mesh.tri.iter().map(|t| mesh.tri_area(t)).collect();
    let coplanar = |i: usize, j: usize| -> bool {
        let (big, small) = if area[i] >= area[j] { (i, j) } else { (j, i) };
        let n = normalize(nrm[big]);
        if dot(n, normalize(nrm[small])) < min_cos {
            return false;
        }
        let p0 = mesh.pos[mesh.tri[big][0] as usize];
        mesh.tri[small].iter().all(|&v| dot(sub(mesh.pos[v as usize], p0), n).abs() <= tol)
    };
    let mut face_of = vec![u32::MAX; nt];
    let mut faces = Vec::new();
    for s in 0..nt {
        if face_of[s] != u32::MAX {
            continue;
        }
        let fid = faces.len() as u32;
        let mut stack = vec![s];
        face_of[s] = fid;
        let mut tris = Vec::new();
        while let Some(t) = stack.pop() {
            tris.push(t as u32);
            let tr = mesh.tri[t];
            for k in 0..3 {
                let e = ekey(tr[k], tr[(k + 1) % 3]);
                let pair = edge_tris[&e];
                let o = if pair[0] as usize == t { pair[1] } else { pair[0] } as usize;
                if face_of[o] == u32::MAX && coplanar(s, o) && coplanar(t, o) {
                    face_of[o] = fid;
                    stack.push(o);
                }
            }
        }
        tris.sort_unstable();
        let mut n = [0.0; 3];
        for &t in &tris {
            n = add(n, nrm[t as usize]);
        }
        let n = normalize(n);
        let point = mesh.pos[mesh.tri[tris[0] as usize][0] as usize];
        faces.push(Face { tris, normal: n, point });
    }
    Ok(Features { faces, face_of, edge_tris })
}

impl Features {
    /// All edges between different faces, as directed edges of the left face.
    pub fn edges(&self, mesh: &Mesh) -> Vec<FEdge> {
        let mut keys: Vec<&(u32, u32)> = self.edge_tris.keys().collect();
        keys.sort_unstable();
        let mut out = Vec::new();
        for e in keys {
            let [t0, t1] = self.edge_tris[e];
            let (f0, f1) = (self.face_of[t0 as usize], self.face_of[t1 as usize]);
            if f0 == f1 {
                continue;
            }
            // Orient: a->b as it appears in t0.
            let tr = mesh.tri[t0 as usize];
            let (a, b) = if (0..3).any(|k| tr[k] == e.0 && tr[(k + 1) % 3] == e.1) { (e.0, e.1) } else { (e.1, e.0) };
            let (n0, n1) = (self.faces[f0 as usize].normal, self.faces[f1 as usize].normal);
            let ang = m::deg(m::acos(dot(n0, n1).clamp(-1.0, 1.0)));
            // Convex when the other face bends away (its far vertex is below face 0).
            let t1r = mesh.tri[t1 as usize];
            let far = t1r.iter().copied().find(|&x| x != a && x != b).unwrap();
            let below = dot(sub(mesh.pos[far as usize], mesh.pos[a as usize]), n0) < 0.0;
            out.push(FEdge { a, b, f_left: f0, f_right: f1, angle: if below { ang } else { -ang } });
        }
        out
    }
}

// ------------------------------------------------------------ selectors

#[derive(Clone, Debug, PartialEq)]
enum Term {
    Dir(V3),
    Vertical,
    Horizontal,
    Convex,
    Concave,
    Outer,
    Inner,
    All,
    Cmp(usize, char, f64),
}

/// Semantic edge selector, e.g. `"top outer"`, `"vertical"`,
/// `"top, bottom"` (comma = or), `"top z>5"`.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeSel {
    groups: Vec<Vec<Term>>,
}

impl EdgeSel {
    pub const HELP: &'static str = "edge selectors combine words: top bottom front back left right (faces the edge touches), vertical horizontal, outer inner (outline or hole of a flat face), convex, concave (inside corners, which are filled), all, and comparisons like z>5 or x<0; separate alternatives with commas, e.g. \"top outer, vertical\"";

    pub fn parse(s: &str) -> Result<EdgeSel, String> {
        let mut groups = Vec::new();
        for g in s.split(',') {
            let mut terms = Vec::new();
            for w in g.split_whitespace() {
                let t = match w {
                    "top" => Term::Dir([0.0, 0.0, 1.0]),
                    "bottom" => Term::Dir([0.0, 0.0, -1.0]),
                    "front" => Term::Dir([0.0, -1.0, 0.0]),
                    "back" => Term::Dir([0.0, 1.0, 0.0]),
                    "left" => Term::Dir([-1.0, 0.0, 0.0]),
                    "right" => Term::Dir([1.0, 0.0, 0.0]),
                    "vertical" => Term::Vertical,
                    "horizontal" => Term::Horizontal,
                    "convex" => Term::Convex,
                    "concave" => Term::Concave,
                    "outer" => Term::Outer,
                    "inner" => Term::Inner,
                    "all" => Term::All,
                    _ => {
                        let c: Vec<char> = w.chars().collect();
                        let ax = match c.first() {
                            Some('x') => 0,
                            Some('y') => 1,
                            Some('z') => 2,
                            _ => return Err(format!("unknown edge selector word `{}`", w)),
                        };
                        let op = *c.get(1).ok_or_else(|| format!("incomplete comparison `{}`", w))?;
                        if !matches!(op, '<' | '>' | '=') {
                            return Err(format!("unknown edge selector word `{}`", w));
                        }
                        let v: f64 = w[2..].parse().map_err(|_| format!("bad number in `{}`", w))?;
                        Term::Cmp(ax, op, v)
                    }
                };
                terms.push(t);
            }
            if terms.is_empty() {
                return Err("empty edge selector".into());
            }
            groups.push(terms);
        }
        Ok(EdgeSel { groups })
    }
}

/// Boundary loops of a planar face, as directed vertex cycles with the face on
/// the left. The first loop returned is the outer one (largest area).
pub fn face_loops(mesh: &Mesh, ft: &Features, f: u32) -> Result<Vec<Vec<u32>>, String> {
    let face = &ft.faces[f as usize];
    let mut next: FxHashMap<u32, u32> = map();
    for &t in &face.tris {
        let tr = mesh.tri[t as usize];
        for k in 0..3 {
            let (a, b) = (tr[k], tr[(k + 1) % 3]);
            let [t0, t1] = ft.edge_tris[&ekey(a, b)];
            let o = if t0 == t { t1 } else { t0 };
            if ft.face_of[o as usize] != f && next.insert(a, b).is_some() {
                return Err("a flat face touches itself at a vertex".into());
            }
        }
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut seen = crate::util::set();
    let mut loops = Vec::new();
    for s in starts {
        if seen.contains(&s) {
            continue;
        }
        let mut l = vec![s];
        seen.insert(s);
        let mut c = next[&s];
        while c != s {
            if !seen.insert(c) {
                return Err("face boundary is not a simple loop".into());
            }
            l.push(c);
            c = *next.get(&c).ok_or("open face boundary")?;
        }
        loops.push(l);
    }
    let (u, v) = plane_axes(face.normal);
    let area = |l: &Vec<u32>| {
        let pts: Vec<P2> = l.iter().map(|&i| to2(mesh.pos[i as usize], face.point, u, v)).collect();
        poly2d::signed_area(&pts)
    };
    loops.sort_by(|a, b| area(b).partial_cmp(&area(a)).unwrap_or(std::cmp::Ordering::Equal));
    Ok(loops)
}

fn plane_axes(n: V3) -> (V3, V3) {
    let u = normalize(crate::math::perp(n));
    let v = cross(n, u);
    (u, v)
}

fn to2(p: V3, o: V3, u: V3, v: V3) -> P2 {
    let d = sub(p, o);
    [dot(d, u), dot(d, v)]
}

fn selected(sel: &EdgeSel, e: &FEdge, mesh: &Mesh, ft: &Features, outer_of: &FxHashMap<(u32, u32), bool>) -> bool {
    let pa = mesh.pos[e.a as usize];
    let pb = mesh.pos[e.b as usize];
    let mid = scale(add(pa, pb), 0.5);
    let dir = normalize(sub(pb, pa));
    let size = mesh.bbox().diag();
    let (nl, nr) = (ft.faces[e.f_left as usize].normal, ft.faces[e.f_right as usize].normal);
    let area_of = |f: u32| ft.faces[f as usize].tris.iter().map(|&t| mesh.tri_area(&mesh.tri[t as usize])).sum::<f64>();
    sel.groups.iter().any(|g| {
        // Faces this group refers to (for outer/inner).
        let dirs: Vec<V3> = g.iter().filter_map(|t| if let Term::Dir(d) = t { Some(*d) } else { None }).collect();
        let face_ok = |n: V3| dirs.is_empty() || dirs.iter().any(|d| dot(*d, n) > 0.99985);
        g.iter().all(|t| match t {
            Term::Dir(d) => dot(*d, nl) > 0.99985 || dot(*d, nr) > 0.99985,
            Term::Vertical => dir[2].abs() > 0.99985,
            Term::Horizontal => dir[2].abs() < 0.0175,
            Term::Convex => e.angle > 0.0,
            Term::Concave => e.angle < 0.0,
            Term::Outer | Term::Inner => {
                // Judge by the larger of the two faces (a cap rather than a
                // facet of a curved wall), restricted to the named faces.
                let want = matches!(t, Term::Outer);
                let mut cands = [(e.a, e.b, nl, area_of(e.f_left)), (e.b, e.a, nr, area_of(e.f_right))];
                cands.sort_by(|p, q| q.3.partial_cmp(&p.3).unwrap_or(std::cmp::Ordering::Equal));
                let named: Vec<_> = cands.iter().filter(|c| face_ok(c.2)).collect();
                named.first().map(|c| outer_of.get(&(c.0, c.1)) == Some(&want)).unwrap_or(false)
            }
            Term::All => true,
            Term::Cmp(ax, op, v) => {
                let c = mid[*ax];
                match op {
                    '<' => c < *v,
                    '>' => c > *v,
                    _ => (c - v).abs() <= size * 1e-6 + 1e-9,
                }
            }
        })
    })
}

/// Chamfer (`fillet = false`) or round the selected edges. Convex edges are
/// cut away with cutter solids; concave edges (inside corners) are filled
/// with filler solids. Where three rounded edges meet at a right-angled
/// corner, the corner becomes a sphere patch.
pub fn edge_round(mesh: &Mesh, d: f64, sel: &EdgeSel, fillet: bool, seg: usize) -> Result<Mesh, String> {
    edge_round_detailed(mesh, d, sel, fillet, seg).map_err(|e| e.msg)
}

/// Why an edge rounding failed. `size` is set when the size is the
/// problem: `Some((true, x))` when it is too large and must stay below `x`,
/// `Some((false, x))` when it is too small to change the part.
#[derive(Clone, Debug)]
pub struct RoundError {
    pub msg: String,
    pub size: Option<(bool, f64)>,
}

impl From<String> for RoundError {
    fn from(msg: String) -> RoundError {
        RoundError { msg, size: None }
    }
}

/// [`edge_round`] with the size limit reported separately.
pub fn edge_round_detailed(mesh: &Mesh, d: f64, sel: &EdgeSel, fillet: bool, seg: usize) -> Result<Mesh, RoundError> {
    let kind = if fillet { "fillet" } else { "chamfer" };
    let ft = features(mesh)?;
    let edges = ft.edges(mesh);
    // Outer/inner classification of boundary loops.
    let mut outer_of: FxHashMap<(u32, u32), bool> = map();
    let mut loops_of: Vec<Vec<Vec<u32>>> = Vec::with_capacity(ft.faces.len());
    for f in 0..ft.faces.len() as u32 {
        let loops = face_loops(mesh, &ft, f).unwrap_or_default();
        for (li, l) in loops.iter().enumerate() {
            for k in 0..l.len() {
                outer_of.insert((l[k], l[(k + 1) % l.len()]), li == 0);
            }
        }
        loops_of.push(loops);
    }
    // Faces only a few grid steps wide are slivers left where earlier
    // operations met tangentially; their edges are not real features.
    let q = crate::boolean::grid_quantum(&[mesh]);
    let thin: Vec<bool> = (0..ft.faces.len())
        .map(|f| {
            let area: f64 = ft.faces[f].tris.iter().map(|&t| mesh.tri_area(&mesh.tri[t as usize])).sum();
            let perim: f64 =
                loops_of[f].iter().map(|l| (0..l.len()).map(|k| len(sub(mesh.pos[l[(k + 1) % l.len()] as usize], mesh.pos[l[k] as usize]))).sum::<f64>()).sum();
            perim > 0.0 && 2.0 * area / perim < 16.0 * q
        })
        .collect();
    let sharp: Vec<&FEdge> = edges.iter().filter(|e| e.angle.abs() > 25.0 && !thin[e.f_left as usize] && !thin[e.f_right as usize]).collect();
    let chosen: Vec<&FEdge> = sharp.iter().copied().filter(|e| selected(sel, e, mesh, &ft, &outer_of)).collect();
    if chosen.is_empty() {
        return Err(format!("no sharp edges match the selector ({} sharp edges in total)", sharp.len()).into());
    }
    // Edge key -> (convex, handled).
    let mut chosen_set: FxHashMap<(u32, u32), (bool, bool)> = map();
    for e in &chosen {
        chosen_set.insert(ekey(e.a, e.b), (e.angle > 0.0, false));
    }
    if let Some((max, e, why)) = size_limit(mesh, &ft, &loops_of, &sharp, &chosen, fillet) {
        if d >= max * (1.0 - 1e-9) {
            return Err(RoundError {
                msg: format!("a {} of {} does not fit on {}: {}; it must be smaller than {}", kind, fmt_num(d), edge_name(mesh, e), why, fmt_num(max)),
                size: Some((true, max)),
            });
        }
    }
    let size = mesh.bbox().diag();
    let margin = d * 0.5 + size * 1e-4;
    let seg = seg.max(1);
    let (mut cutters, mut fillers): (Vec<Mesh>, Vec<Mesh>) = (Vec::new(), Vec::new());
    // 1. Whole loops of flat faces whose neighbouring walls are perpendicular.
    for (f, loops) in loops_of.iter().enumerate() {
        let face = &ft.faces[f];
        for l in loops {
            let ks: Vec<(u32, u32)> = (0..l.len()).map(|k| ekey(l[k], l[(k + 1) % l.len()])).collect();
            let Some(&(convex, false)) = chosen_set.get(&ks[0]) else { continue };
            if !ks.iter().all(|k| chosen_set.get(k) == Some(&(convex, false))) {
                continue;
            }
            let perpendicular = ks.iter().all(|k| {
                let [t0, t1] = ft.edge_tris[k];
                let o = if ft.face_of[t0 as usize] as usize == f { t1 } else { t0 };
                let n = ft.faces[ft.face_of[o as usize] as usize].normal;
                dot(n, face.normal).abs() < 0.0175
            });
            if !perpendicular {
                continue;
            }
            let cs = loop_section(d, fillet, seg, margin, convex);
            let ring = loop_cutter(mesh, face, l, &cs, d).map_err(|e| format!("{} (the edge loop through {})", e, at(mesh.pos[l[0] as usize])))?;
            for k in ks {
                chosen_set.insert(k, (convex, true));
            }
            if convex {
                cutters.push(ring);
            } else {
                fillers.push(ring);
            }
        }
    }
    // Is a point (on the plane of face f) inside that face?
    let inside = |f: u32, p: V3| -> bool {
        let face = &ft.faces[f as usize];
        let (u, v) = plane_axes(face.normal);
        let q = to2(p, face.point, u, v);
        let mut wn = 0;
        for l in &loops_of[f as usize] {
            for k in 0..l.len() {
                let a = to2(mesh.pos[l[k] as usize], face.point, u, v);
                let b = to2(mesh.pos[l[(k + 1) % l.len()] as usize], face.point, u, v);
                if (a[1] <= q[1]) != (b[1] <= q[1]) {
                    let x = a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    if x > q[0] {
                        wn += 1;
                    }
                }
            }
        }
        wn % 2 == 1
    };
    // 2. Remaining edges: straight prisms along each edge.
    for e in &chosen {
        if chosen_set[&ekey(e.a, e.b)].1 {
            continue;
        }
        let p = edge_cutter(mesh, &ft, e, d, fillet, seg, margin, &inside)?;
        if e.angle > 0.0 {
            cutters.push(p);
        } else {
            fillers.push(p);
        }
    }
    // 3. Right-angled corners where three rounded edges meet.
    if fillet {
        for (convex, c) in corner_patches(mesh, &chosen, &sharp, d, seg, margin)? {
            if convex {
                cutters.push(c);
            } else {
                fillers.push(c);
            }
        }
    }
    let mut out = mesh.clone();
    if !fillers.is_empty() {
        let fill = union_all(fillers).map_err(|e| format!("could not combine the inside-corner fillers: {}", e.msg))?;
        out = boolean(&out, &fill, BoolOp::Union).map_err(|e| e.msg)?;
    }
    if !cutters.is_empty() {
        let cut = union_all(cutters).map_err(|e| format!("could not combine the edge cutters: {}", e.msg))?;
        out = boolean(&out, &cut, BoolOp::Difference).map_err(|e| e.msg)?;
    }
    // The checks above should make these impossible; never return an empty
    // or untouched solid without saying so.
    if out.is_empty() {
        return Err(RoundError { msg: format!("a {} of {} removes the whole part", kind, fmt_num(d)), size: None });
    }
    let (v0, v1) = (mesh.volume(), out.volume());
    if (v1 - v0).abs() <= 1e-12 * v0.abs() {
        return Err(RoundError { msg: format!("a {} of {} is too small to change the part", kind, fmt_num(d)), size: Some((false, d)) });
    }
    Ok(out)
}

/// The size from which a rounding no longer fits: the smallest, over the
/// selected edges, of the room across each face next to the edge. A rounding
/// of size d reaches `k * d` into each of its faces (k = 1 for a chamfer,
/// 1 / tan(half the corner angle) for a fillet); measured across the face
/// from points along the edge, that must end before the face does (at a
/// sharp edge), or before the rounding of a selected edge on the far side
/// begins. Returns the limit, the edge that sets it and a description of
/// the face.
fn size_limit<'a>(
    mesh: &Mesh,
    ft: &Features,
    loops_of: &[Vec<Vec<u32>>],
    sharp: &[&FEdge],
    chosen: &[&'a FEdge],
    fillet: bool,
) -> Option<(f64, &'a FEdge, String)> {
    let reach = |e: &FEdge| if fillet { 1.0 / m::tan(m::rad(180.0 - e.angle.abs()) / 2.0) } else { 1.0 };
    let mut k_of: FxHashMap<(u32, u32), f64> = map();
    for e in chosen {
        k_of.insert(ekey(e.a, e.b), reach(e));
    }
    let mut is_sharp = crate::util::set();
    for e in sharp {
        is_sharp.insert(ekey(e.a, e.b));
    }
    let eps = mesh.bbox().diag() * 1e-9;
    let mut best: Option<(f64, &FEdge, String)> = None;
    for e in chosen {
        let key = ekey(e.a, e.b);
        let k = k_of[&key];
        let (pa, pb) = (mesh.pos[e.a as usize], mesh.pos[e.b as usize]);
        let t = normalize(sub(pb, pa));
        for f in [e.f_left, e.f_right] {
            let face = &ft.faces[f as usize];
            // Direction across the face, away from the edge: towards the third
            // corner of the edge's triangle in this face.
            let [t0, t1] = ft.edge_tris[&key];
            let tri = if ft.face_of[t0 as usize] == f { t0 } else { t1 };
            let far = mesh.tri[tri as usize].iter().copied().find(|&x| x != e.a && x != e.b).unwrap_or(e.a);
            let mut u = normalize(cross(face.normal, t));
            if dot(u, sub(mesh.pos[far as usize], pa)) < 0.0 {
                u = scale(u, -1.0);
            }
            let (ax, ay) = plane_axes(face.normal);
            let dir = [dot(u, ax), dot(u, ay)];
            for frac in [0.25, 0.5, 0.75] {
                let o = to2(add(pa, scale(sub(pb, pa), frac)), face.point, ax, ay);
                // First boundary segment the ray crosses.
                let mut hit: Option<(f64, u32, u32)> = None;
                for l in &loops_of[f as usize] {
                    for i in 0..l.len() {
                        let (a, b) = (l[i], l[(i + 1) % l.len()]);
                        if ekey(a, b) == key {
                            continue;
                        }
                        let p = to2(mesh.pos[a as usize], face.point, ax, ay);
                        let q = to2(mesh.pos[b as usize], face.point, ax, ay);
                        let s = [q[0] - p[0], q[1] - p[1]];
                        let den = dir[0] * s[1] - dir[1] * s[0];
                        if den.abs() < 1e-12 * m::hypot(s[0], s[1]) {
                            continue;
                        }
                        let w = [p[0] - o[0], p[1] - o[1]];
                        let dist = (w[0] * s[1] - w[1] * s[0]) / den;
                        let along = (w[0] * dir[1] - w[1] * dir[0]) / den;
                        if dist > eps && (-1e-9..=1.0 + 1e-9).contains(&along) && hit.is_none_or(|h| dist < h.0) {
                            hit = Some((dist, a, b));
                        }
                    }
                }
                let Some((dist, a, b)) = hit else { continue };
                // Only a sharp edge ends the face: past a smooth one (between
                // the facets of a curved wall, or into a sliver) the surface
                // goes on. Leaving through a neighbouring edge of the same
                // corner (an acute corner) says nothing about the size either.
                if !is_sharp.contains(&ekey(a, b)) || [a, b].iter().any(|v| *v == e.a || *v == e.b) {
                    continue;
                }
                let (max, why) = match k_of.get(&ekey(a, b)) {
                    Some(k2) => (dist / (k + k2), format!("the face next to it is {} across and the edge on its far side is rounded too", fmt_num(dist))),
                    None => (dist / k, format!("the face next to it is only {} across", fmt_num(dist))),
                };
                if best.as_ref().is_none_or(|b| max < b.0) {
                    best = Some((max, e, why));
                }
            }
        }
    }
    best
}

fn at(p: V3) -> String {
    format!("[{}, {}, {}]", fmt_num(p[0]), fmt_num(p[1]), fmt_num(p[2]))
}

fn edge_name(mesh: &Mesh, e: &FEdge) -> String {
    format!("the {} edge from {} to {}", if e.angle > 0.0 { "convex" } else { "concave" }, at(mesh.pos[e.a as usize]), at(mesh.pos[e.b as usize]))
}

/// Cross-section of a loop cutter (convex) or filler (concave) in
/// (inset into the face, height along the face normal) coordinates.
fn loop_section(d: f64, fillet: bool, seg: usize, margin: f64, convex: bool) -> Vec<P2> {
    let mut cs: Vec<P2> = Vec::new();
    if convex {
        // Wall point below the face, round to the face point, out into the air.
        if fillet {
            for i in 0..=seg {
                let (s, c) = m::sincos_deg(90.0 * i as f64 / seg as f64);
                cs.push([d - d * c, -d + d * s]);
            }
        } else {
            cs.push([0.0, -d]);
            cs.push([d, 0.0]);
        }
        cs.push([d, margin]);
        cs.push([-margin, margin]);
        cs.push([-margin, -d]);
    } else {
        // Wall point above the face, round to the face point, then back
        // through the material.
        if fillet {
            for i in 0..=seg {
                let (s, c) = m::sincos_deg(90.0 * i as f64 / seg as f64);
                cs.push([d - d * c, d - d * s]);
            }
        } else {
            cs.push([0.0, d]);
            cs.push([d, 0.0]);
        }
        cs.push([d, -margin]);
        cs.push([-margin, -margin]);
        cs.push([-margin, d]);
    }
    cs
}

/// Sphere patches for right-angled corners where exactly three selected
/// edges of the same kind meet: the corner cube minus a ball, cut away
/// (convex) or added (concave).
fn corner_patches(mesh: &Mesh, chosen: &[&FEdge], sharp: &[&FEdge], d: f64, seg: usize, margin: f64) -> Result<Vec<(bool, Mesh)>, String> {
    let mut at_v: FxHashMap<u32, Vec<(V3, bool)>> = map();
    let mut sharp_n: FxHashMap<u32, usize> = map();
    for e in sharp {
        for v in [e.a, e.b] {
            *sharp_n.entry(v).or_insert(0) += 1;
        }
    }
    for e in chosen {
        let (pa, pb) = (mesh.pos[e.a as usize], mesh.pos[e.b as usize]);
        at_v.entry(e.a).or_default().push((normalize(sub(pb, pa)), e.angle > 0.0));
        at_v.entry(e.b).or_default().push((normalize(sub(pa, pb)), e.angle > 0.0));
    }
    let mut vs: Vec<u32> = at_v.keys().copied().collect();
    vs.sort_unstable();
    let mut out = Vec::new();
    for v in vs {
        let es = &at_v[&v];
        if es.len() != 3 || sharp_n[&v] != 3 || es.iter().any(|e| e.1 != es[0].1) {
            continue;
        }
        let (e1, e2, e3) = (es[0].0, es[1].0, es[2].0);
        if dot(e1, e2).abs() > 0.0175 || dot(e2, e3).abs() > 0.0175 || dot(e1, e3).abs() > 0.0175 {
            continue;
        }
        let o = mesh.pos[v as usize];
        let pt = |a: f64, b: f64, c: f64| add(o, add(add(scale(e1, a), scale(e2, b)), scale(e3, c)));
        let mut cube = Mesh::new();
        for k in 0..8 {
            let f = |bit: usize| if k & bit != 0 { d } else { -margin };
            cube.pos.push(pt(f(1), f(2), f(4)));
        }
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            cube.tri.push([q[0], q[1], q[2]]);
            cube.tri.push([q[0], q[2], q[3]]);
        }
        if cube.volume() < 0.0 {
            cube = cube.flipped();
        }
        // UV ball with its pole along e3, so that its meridians at 0 and 90
        // degrees and its equator match the edge profiles exactly.
        let mut ball = Mesh::new();
        let c = pt(d, d, d);
        let (nlat, nlon) = (2 * seg, 4 * seg);
        ball.pos.push(add(c, scale(e3, d)));
        for i in 1..nlat {
            let (sp, cp) = m::sincos_deg(180.0 * i as f64 / nlat as f64);
            for j in 0..nlon {
                let (st, ct) = m::sincos_deg(360.0 * j as f64 / nlon as f64);
                ball.pos.push(add(c, add(add(scale(e1, d * sp * ct), scale(e2, d * sp * st)), scale(e3, d * cp))));
            }
        }
        ball.pos.push(add(c, scale(e3, -d)));
        let ring = |i: usize, j: usize| (1 + (i - 1) * nlon + j % nlon) as u32;
        let south = ball.pos.len() as u32 - 1;
        for j in 0..nlon {
            ball.tri.push([0, ring(1, j), ring(1, j + 1)]);
            ball.tri.push([south, ring(nlat - 1, j + 1), ring(nlat - 1, j)]);
        }
        for i in 1..nlat - 1 {
            for j in 0..nlon {
                ball.tri.push([ring(i, j), ring(i + 1, j), ring(i + 1, j + 1)]);
                ball.tri.push([ring(i, j), ring(i + 1, j + 1), ring(i, j + 1)]);
            }
        }
        if ball.volume() < 0.0 {
            ball = ball.flipped();
        }
        let patch = boolean(&cube, &ball, BoolOp::Difference).map_err(|e| format!("could not round the corner at {}: {}", at(o), e.msg))?;
        out.push((es[0].1, patch));
    }
    Ok(out)
}

/// Ring-shaped cutter or filler along a whole boundary loop of a flat face.
fn loop_cutter(mesh: &Mesh, face: &Face, l: &[u32], cs: &[P2], d: f64) -> Result<Mesh, String> {
    let (u, v) = plane_axes(face.normal);
    let n = face.normal;
    let o = face.point;
    let pts: Vec<P2> = l.iter().map(|&i| to2(mesh.pos[i as usize], o, u, v)).collect();
    // Boolean results can split a straight outline edge into collinear
    // pieces; a short piece would turn around when the outline is inset.
    let mut poly = poly2d::simplify(&pts, d * 1e-4);
    if poly.len() < 3 {
        return Err("degenerate face outline".into());
    }
    let ccw = poly2d::signed_area(&poly) > 0.0;
    // offset() expects CCW input; holes are clockwise, so flip them.
    if !ccw {
        poly.reverse();
    }
    // Inset into the material: inward for outlines, outward for holes.
    let sgn = if ccw { -1.0 } else { 1.0 };
    let deep = poly2d::offset(&poly, sgn * d);
    if !poly2d::is_simple(&deep) || (poly2d::signed_area(&deep) <= 0.0) {
        return Err(format!("{} does not fit inside a face outline (a face is too narrow); use a smaller size", fmt_num(d)));
    }
    let rings: Vec<Vec<P2>> = cs.iter().map(|q| poly2d::offset(&poly, sgn * q[0])).collect();
    // Every offset edge must keep its direction (otherwise the outline was
    // turned inside out by a size larger than the face).
    let keeps_direction = |r: &Vec<P2>| {
        r.len() == poly.len()
            && (0..poly.len()).all(|i| {
                let j = (i + 1) % poly.len();
                let (a, b) = ([poly[j][0] - poly[i][0], poly[j][1] - poly[i][1]], [r[j][0] - r[i][0], r[j][1] - r[i][1]]);
                a[0] * b[0] + a[1] * b[1] > 0.0
            })
    };
    for r in &rings {
        if !poly2d::is_simple(r) || !keeps_direction(r) {
            return Err(format!("{} does not fit inside a face outline (a face is too narrow); use a smaller size", fmt_num(d)));
        }
    }
    let np = poly.len();
    let nc = cs.len();
    let mut out = Mesh::new();
    for (j, r) in rings.iter().enumerate() {
        for q in r {
            out.pos.push(add(o, add(add(scale(u, q[0]), scale(v, q[1])), scale(n, cs[j][1]))));
        }
    }
    for j in 0..nc {
        let j2 = (j + 1) % nc;
        for i in 0..np {
            let i2 = (i + 1) % np;
            let (a, b, c, e) = ((j * np + i) as u32, (j * np + i2) as u32, (j2 * np + i2) as u32, (j2 * np + i) as u32);
            out.tri.push([a, b, c]);
            out.tri.push([a, c, e]);
        }
    }
    if out.volume() < 0.0 {
        out = out.flipped();
    }
    Ok(out)
}

/// Prism along one straight edge: a cutter for a convex edge, a filler for
/// a concave one.
#[allow(clippy::too_many_arguments)]
fn edge_cutter(mesh: &Mesh, ft: &Features, e: &FEdge, d: f64, fillet: bool, seg: usize, margin: f64, inside: &dyn Fn(u32, V3) -> bool) -> Result<Mesh, String> {
    let pa = mesh.pos[e.a as usize];
    let pb = mesh.pos[e.b as usize];
    let t = normalize(sub(pb, pa));
    let (n1, n2) = (ft.faces[e.f_left as usize].normal, ft.faces[e.f_right as usize].normal);
    // In-face directions perpendicular to the edge, pointing into each face:
    // away from the other face's normal at a convex edge, towards it at a
    // concave one.
    let sg = if e.angle > 0.0 { 1.0 } else { -1.0 };
    let mut u1 = normalize(cross(n1, t));
    if sg * dot(u1, n2) > 0.0 {
        u1 = scale(u1, -1.0);
    }
    let mut u2 = normalize(cross(n2, t));
    if sg * dot(u2, n1) > 0.0 {
        u2 = scale(u2, -1.0);
    }
    // Angle between the two faces, on the side being rounded.
    let alpha = m::acos(dot(u1, u2).clamp(-1.0, 1.0));
    if alpha < 0.05 || alpha > std::f64::consts::PI - 0.05 {
        return Err(format!("{} is too sharp or too flat to round; leave it out of the selector", edge_name(mesh, e)));
    }
    let half = alpha / 2.0;
    // Tangent distance from the edge and the profile in the cross-section.
    let tl = if fillet { d / m::tan(half) } else { d };
    // A filler for an inside corner must lie on both faces all along the
    // edge (a cutter for an outside corner only removes material).
    if e.angle < 0.0 {
        let el = len(sub(pb, pa));
        for i in 0..=8 {
            let f = (1e-4 + (1.0 - 2e-4) * i as f64 / 8.0) * el;
            let base = add(pa, scale(t, f));
            for (face, u) in [(e.f_left, u1), (e.f_right, u2)] {
                if !inside(face, add(base, scale(u, tl * 0.999))) {
                    return Err(format!(
                        "a rounding of {} does not fit on {}: a face next to it is narrower than that along part of the edge; use a smaller size or leave the edge out (e.g. add `convex` to the selector)",
                        fmt_num(d),
                        edge_name(mesh, e)
                    ));
                }
            }
        }
    }
    let bis = normalize(add(u1, u2));
    let mut cs: Vec<V3> = Vec::new();
    if fillet {
        let c = scale(bis, d / m::sin(half));
        let t1 = scale(u1, tl);
        let t2 = scale(u2, tl);
        let a0 = sub(t1, c);
        let a1 = sub(t2, c);
        let ang = m::acos((dot(a0, a1) / (len(a0) * len(a1))).clamp(-1.0, 1.0));
        let ax = normalize(cross(a0, a1));
        for i in 0..=seg {
            let th = ang * i as f64 / seg as f64;
            let rot = crate::math::Xform::rotate(ax, m::deg(th));
            cs.push(add(c, rot.vector(a0)));
        }
    } else {
        cs.push(scale(u1, d));
        cs.push(scale(u2, d));
    }
    cs.push(scale(bis, -margin));
    // Make the cross-section counter-clockwise in the (u1, t x u1) frame.
    let w = cross(t, u1);
    let mut cap: Vec<P2> = cs.iter().map(|q| [dot(*q, u1), dot(*q, w)]).collect();
    if poly2d::signed_area(&cap) < 0.0 {
        cs.reverse();
        cap.reverse();
    }
    let np = cs.len();
    let mut out = Mesh::new();
    for base in [pa, pb] {
        for q in &cs {
            out.pos.push(add(base, *q));
        }
    }
    for i in 0..np {
        let i2 = (i + 1) % np;
        let (a, b, c, e2) = (i as u32, i2 as u32, (np + i2) as u32, (np + i) as u32);
        out.tri.push([a, b, c]);
        out.tri.push([a, c, e2]);
    }
    let tris = poly2d::triangulate(&cap).map_err(|err| format!("could not build the cutter for {}: {}", edge_name(mesh, e), err))?;
    for tr in tris {
        out.tri.push([tr[0], tr[2], tr[1]]);
        out.tri.push([np as u32 + tr[0], np as u32 + tr[1], np as u32 + tr[2]]);
    }
    if out.volume() < 0.0 {
        out = out.flipped();
    }
    let r = out.report();
    if !r.is_solid() {
        return Err(format!("could not build the cutter for {}: {}", edge_name(mesh, e), r.problems()));
    }
    Ok(out)
}

// ------------------------------------------------------------ shell

/// Hollow a solid: keep a wall of thickness `t`. `open` names a side to leave
/// open ("top", "bottom", "left", "right", "front", "back" or "").
pub fn shell(f: &Rc<Field>, t: f64, open: &str, res: f64) -> Result<Mesh, String> {
    let open_side = match open {
        "" | "none" => None,
        "top" => Some((2, 1.0)),
        "bottom" => Some((2, -1.0)),
        "right" => Some((0, 1.0)),
        "left" => Some((0, -1.0)),
        "back" => Some((1, 1.0)),
        "front" => Some((1, -1.0)),
        _ => return Err(format!("unknown side \"{}\" (use top, bottom, left, right, front, back)", open)),
    };
    let bb = f.bbox;
    let cavity = Rc::new(Field::cavity(f.clone(), t, open_side.map(|(ax, s)| (ax, s, if s > 0.0 { bb.max[ax] - 2.0 * t } else { bb.min[ax] + 2.0 * t }))));
    if cavity.bbox.is_empty() {
        return Err("the wall is thicker than the part".into());
    }
    let inner = cavity.mesh(res)?;
    if inner.tri.is_empty() {
        return Err(format!("the wall thickness {} leaves no cavity", fmt_num(t)));
    }
    match &f.node {
        crate::sdf::Node::Mesh(md) => {
            let outer = md.mesh();
            boolean(&outer, &inner, BoolOp::Difference).map_err(|e| e.msg)
        }
        _ => {
            let outer = f.mesh(res)?;
            boolean(&outer, &inner, BoolOp::Difference).map_err(|e| e.msg)
        }
    }
}

// ------------------------------------------------------------ sweep & loft

/// Sweep a 2D profile along a 3D polyline with mitred corners. A path whose
/// last point equals the first is closed into a ring.
pub fn sweep(profile: &[P2], path: &[V3]) -> Result<Mesh, String> {
    let mut path: Vec<V3> = path.to_vec();
    path.dedup_by(|a, b| len(sub(*a, *b)) == 0.0);
    if path.len() < 2 {
        return Err("the path needs at least 2 distinct points".into());
    }
    let closed = path.len() > 3 && len(sub(path[0], *path.last().unwrap())) < 1e-12 * (1.0 + len(path[0]));
    if closed {
        path.pop();
    }
    let n = path.len();
    let nseg = if closed { n } else { n - 1 };
    let dir = |i: usize| normalize(sub(path[(i + 1) % n], path[i]));
    // Parallel-transport frames for every segment.
    let mut frames: Vec<(V3, V3)> = Vec::with_capacity(nseg);
    let d0 = dir(0);
    let mut nn = normalize(crate::math::perp(d0));
    if d0[2].abs() < 0.9 {
        // Prefer "up" as the profile's y direction when the path is not vertical.
        let up = [0.0, 0.0, 1.0];
        nn = normalize(cross(up, d0));
    }
    frames.push((nn, cross(d0, nn)));
    for s in 1..nseg {
        let (a, b) = (dir(s - 1), dir(s));
        let ax = cross(a, b);
        let mut n1 = frames[s - 1].0;
        if len(ax) > 1e-12 {
            let ang = m::deg(m::atan2(len(ax), dot(a, b)));
            n1 = crate::math::Xform::rotate(ax, ang).vector(n1);
        }
        n1 = normalize(sub(n1, scale(b, dot(n1, b))));
        frames.push((n1, cross(b, n1)));
    }
    let mut prof = profile.to_vec();
    if poly2d::signed_area(&prof) < 0.0 {
        prof.reverse();
    }
    let np = prof.len();
    // Rings at every path vertex, on the bisector plane.
    let mut out = Mesh::new();
    for i in 0..n {
        let (sin, sout) = if closed {
            ((i + nseg - 1) % nseg, i)
        } else if i == 0 {
            (0, 0)
        } else if i == n - 1 {
            (nseg - 1, nseg - 1)
        } else {
            (i - 1, i)
        };
        let din = dir(sin);
        let dout = dir(sout);
        let tb = normalize(add(din, dout));
        let (fx, fy) = frames[sin];
        let cosv = dot(din, tb);
        if cosv < 0.05 {
            return Err(format!("the path turns back on itself at point {}", i + 1));
        }
        for q in &prof {
            let x = add(scale(fx, q[0]), scale(fy, q[1]));
            let tt = -dot(x, tb) / cosv;
            out.pos.push(add(path[i], add(x, scale(din, tt))));
        }
    }
    let rings = n;
    let last = if closed { rings } else { rings - 1 };
    for r in 0..last {
        let r2 = (r + 1) % rings;
        for k in 0..np {
            let k2 = (k + 1) % np;
            let (a, b, c, d) = ((r * np + k) as u32, (r * np + k2) as u32, (r2 * np + k2) as u32, (r2 * np + k) as u32);
            out.tri.push([a, b, c]);
            out.tri.push([a, c, d]);
        }
    }
    if !closed {
        let tris = poly2d::triangulate(&prof)?;
        let off = ((rings - 1) * np) as u32;
        for t in tris {
            out.tri.push([t[0], t[2], t[1]]);
            out.tri.push([off + t[0], off + t[1], off + t[2]]);
        }
    }
    if out.volume() < 0.0 {
        out = out.flipped();
    }
    if crate::selfx::self_intersections(&out, 1) > 0 {
        return Err("the swept solid intersects itself (a bend is tighter than the profile, or the path crosses itself)".into());
    }
    Ok(out)
}

/// An outline with a parameter in [0, 1) at every vertex, increasing
/// counter-clockwise from `u[0]`, the smallest. Points between two vertices
/// lie on the straight edge joining them, at a linear parameter. Rings of
/// different profiles correspond where their parameters are equal.
struct Ring {
    pts: Vec<P2>,
    u: Vec<f64>,
}

impl Ring {
    /// Vertices with their parameters (any real numbers, taken modulo 1,
    /// increasing cyclically in vertex order).
    fn new(pts: &[P2], u: &[f64]) -> Ring {
        let u: Vec<f64> = u.iter().map(|&x| frac(x)).collect();
        let first = (0..u.len()).min_by(|&a, &b| u[a].partial_cmp(&u[b]).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(0);
        let n = pts.len();
        Ring { pts: (0..n).map(|i| pts[(first + i) % n]).collect(), u: (0..n).map(|i| u[(first + i) % n]).collect() }
    }

    /// The point at parameter t (taken modulo 1).
    fn at(&self, t: f64) -> P2 {
        let n = self.u.len();
        let t = frac(t);
        let i = self.u.partition_point(|&x| x <= t);
        let (a, b, ua, ub) = match i {
            0 => (n - 1, 0, self.u[n - 1] - 1.0, self.u[0]),
            _ if i == n => (n - 1, 0, self.u[n - 1], self.u[0] + 1.0),
            _ => (i - 1, i, self.u[i - 1], self.u[i]),
        };
        let s = if ub > ua { ((t - ua) / (ub - ua)).clamp(0.0, 1.0) } else { 0.0 };
        let (p, q) = (self.pts[a], self.pts[b]);
        [p[0] + (q[0] - p[0]) * s, p[1] + (q[1] - p[1]) * s]
    }
}

/// x modulo 1, in [0, 1).
fn frac(x: f64) -> f64 {
    let r = x - m::floor(x);
    if r < 1.0 {
        r
    } else {
        0.0
    }
}

/// Area centroid and size (square root of the area) of a CCW outline, used
/// to compare the shapes of outlines of different sizes and positions.
fn outline_frame(p: &[P2]) -> (P2, f64) {
    let n = p.len();
    let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (q, r) = (p[i], p[(i + 1) % n]);
        let w = q[0] * r[1] - r[0] * q[1];
        a += w;
        cx += (q[0] + r[0]) * w;
        cy += (q[1] + r[1]) * w;
    }
    if a.abs() < 1e-300 {
        return (p[0], 1.0);
    }
    ([cx / (3.0 * a), cy / (3.0 * a)], m::sqrt((a * 0.5).abs()))
}

/// How far apart two corresponding rings are, after moving both to their
/// centroids and scaling them to unit size: the integral over the parameter
/// of the squared distance between corresponding points (both rings are
/// linear between consecutive vertex parameters, so this is exact).
fn ring_mismatch(a: &Ring, fa: (P2, f64), b: &Ring, fb: (P2, f64)) -> f64 {
    // Both parameter lists are sorted: merge them.
    let mut ts: Vec<f64> = Vec::with_capacity(a.u.len() + b.u.len());
    let (mut i, mut j) = (0, 0);
    while i < a.u.len() || j < b.u.len() {
        if j == b.u.len() || (i < a.u.len() && a.u[i] <= b.u[j]) {
            ts.push(a.u[i]);
            i += 1;
        } else {
            ts.push(b.u[j]);
            j += 1;
        }
    }
    let d = |t: f64| {
        let (p, q) = (a.at(t), b.at(t));
        [(q[0] - fb.0[0]) / fb.1 - (p[0] - fa.0[0]) / fa.1, (q[1] - fb.0[1]) / fb.1 - (p[1] - fa.0[1]) / fa.1]
    };
    let mut sum = 0.0;
    for i in 0..ts.len() {
        let (t0, t1) = (ts[i], if i + 1 < ts.len() { ts[i + 1] } else { ts[0] + 1.0 });
        let (d0, d1) = (d(t0), d(t1));
        sum += (t1 - t0) * (d0[0] * d0[0] + d0[1] * d0[1] + d0[0] * d1[0] + d0[1] * d1[1] + d1[0] * d1[0] + d1[1] * d1[1]) / 3.0;
    }
    sum
}

/// Parameters for the vertices of `p` that make it correspond to `prev`
/// with as little twist as possible. Outlines with the same number of
/// vertices are matched vertex to vertex (corner to corner) with the best
/// rotation of the numbering, unless matching by arc length fits much
/// better (a square to a diamond); otherwise the parameter is the arc
/// length, started where it fits best.
fn correspond(prev: &Ring, fprev: (P2, f64), p: &[P2]) -> Ring {
    let fp = outline_frame(p);
    let n = p.len();
    let np: Vec<P2> = p.iter().map(|&q| [(q[0] - fp.0[0]) / fp.1, (q[1] - fp.0[1]) / fp.1]).collect();
    let nq: Vec<P2> = prev.pts.iter().map(|&q| [(q[0] - fprev.0[0]) / fprev.1, (q[1] - fprev.0[1]) / fprev.1]).collect();
    let w = arc_params(p);
    // Start offsets for the arc length that put each vertex of one outline
    // on the nearest point of the other.
    let mut offs: Vec<f64> = Vec::with_capacity(n + nq.len());
    for (k, &x) in np.iter().enumerate() {
        offs.push(nearest_param(x, &nq, &prev.u) - w[k]);
    }
    for (j, &x) in nq.iter().enumerate() {
        offs.push(prev.u[j] - nearest_param(x, &np, &w));
    }
    // Candidates: arc length from each offset, then (same vertex count only)
    // vertex to vertex with each rotation of the numbering.
    let shifts = if n == prev.pts.len() { n } else { 0 };
    let mut best: [Option<(f64, Ring)>; 2] = [None, None];
    for c in 0..offs.len() + shifts {
        let (kind, u): (usize, Vec<f64>) = match c.checked_sub(offs.len()) {
            None => (0, w.iter().map(|x| x + offs[c]).collect()),
            Some(s) => (1, (0..n).map(|k| prev.u[(k + s) % n]).collect()),
        };
        let r = Ring::new(p, &u);
        let cost = ring_mismatch(prev, fprev, &r, fp);
        if best[kind].as_ref().is_none_or(|b| cost < b.0) {
            best[kind] = Some((cost, r));
        }
    }
    match best {
        [Some(arc), Some(vtx)] => {
            if vtx.0 <= 2.0 * arc.0 {
                vtx.1
            } else {
                arc.1
            }
        }
        [Some(arc), None] => arc.1,
        _ => unreachable!("an outline has vertices"),
    }
}

/// Arc length from vertex 0 to each vertex, as a fraction of the perimeter.
fn arc_params(p: &[P2]) -> Vec<f64> {
    let n = p.len();
    let mut w = Vec::with_capacity(n);
    let mut acc = 0.0;
    for i in 0..n {
        w.push(acc);
        acc += m::hypot(p[(i + 1) % n][0] - p[i][0], p[(i + 1) % n][1] - p[i][1]);
    }
    w.iter().map(|x| x / acc).collect()
}

/// Parameter of the point of the closed outline `set` (vertex parameters
/// `u`) nearest to x.
fn nearest_param(x: P2, set: &[P2], u: &[f64]) -> f64 {
    let k = set.len();
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..k {
        let (a, b) = (set[i], set[(i + 1) % k]);
        let ab = [b[0] - a[0], b[1] - a[1]];
        let l2 = ab[0] * ab[0] + ab[1] * ab[1];
        let s = if l2 > 0.0 { (((x[0] - a[0]) * ab[0] + (x[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let d = [a[0] + ab[0] * s - x[0], a[1] + ab[1] * s - x[1]];
        let dd = d[0] * d[0] + d[1] * d[1];
        if dd < best.0 {
            let (ua, ub) = (u[i], if i + 1 < k { u[i + 1] } else { u[0] + 1.0 });
            best = (dd, ua + (ub - ua) * s);
        }
    }
    best.1
}

/// Loft through horizontal profiles at the given heights. Every vertex of
/// every profile is a vertex of the result; where profiles have different
/// vertices, the others gain points on their edges at the corresponding
/// places, so that lofting a profile to a copy of itself is an exact prism.
pub fn loft(profiles: &[Vec<P2>], zs: &[f64]) -> Result<Mesh, String> {
    if zs.windows(2).any(|w| w[1] <= w[0]) {
        return Err("z heights must increase".into());
    }
    if profiles.len() < 2 || profiles.len() != zs.len() {
        return Err("give at least 2 profiles and one z height per profile".into());
    }
    let mut outlines = Vec::with_capacity(profiles.len());
    for p in profiles {
        let mut q = poly2d::clean(p);
        if q.len() < 3 || poly2d::signed_area(&q) == 0.0 {
            return Err("a profile needs at least 3 points around a non-zero area".into());
        }
        if poly2d::signed_area(&q) < 0.0 {
            q.reverse();
        }
        outlines.push(q);
    }
    let nmax = outlines.iter().map(|p| p.len()).max().unwrap_or(3);
    // Corresponding parameters, each profile matched to the one below it.
    let frames: Vec<(P2, f64)> = outlines.iter().map(|p| outline_frame(p)).collect();
    let mut params: Vec<Ring> = Vec::with_capacity(outlines.len());
    params.push(Ring::new(&outlines[0], &arc_params(&outlines[0])));
    for i in 1..outlines.len() {
        let r = correspond(&params[i - 1], frames[i - 1], &outlines[i]);
        params.push(r);
    }
    // One shared list of parameters: every vertex of every profile, with
    // parameters closer than TOL merged (at most one vertex of a profile
    // in each group).
    const TOL: f64 = 1e-6;
    // Each ring's parameters are sorted; a parameter within TOL of 1 counts
    // as just below 0, so that ring starts with it. Merge the rings in
    // order of parameter (ties: lower profile first).
    let key = |pi: usize, vi: usize| {
        let u = params[pi].u[vi];
        if u > 1.0 - TOL {
            u - 1.0
        } else {
            u
        }
    };
    let starts: Vec<usize> = params.iter().enumerate().map(|(pi, r)| (0..r.u.len()).find(|&vi| key(pi, vi) < 0.0).unwrap_or(0)).collect();
    let mut next = vec![0usize; params.len()];
    let total: usize = params.iter().map(|r| r.u.len()).sum();
    let mut groups: Vec<(f64, Vec<Option<usize>>)> = Vec::new();
    for _ in 0..total {
        let mut pick: Option<(f64, usize, usize)> = None;
        for (pi, r) in params.iter().enumerate() {
            if next[pi] < r.u.len() {
                let vi = (starts[pi] + next[pi]) % r.u.len();
                let u = key(pi, vi);
                if pick.is_none_or(|p| u < p.0) {
                    pick = Some((u, pi, vi));
                }
            }
        }
        let Some((u, pi, vi)) = pick else { break };
        next[pi] += 1;
        match groups.last_mut() {
            Some((t, own)) if u - *t <= TOL && own[pi].is_none() => own[pi] = Some(vi),
            _ => {
                let mut own = vec![None; params.len()];
                own[pi] = Some(vi);
                groups.push((u, own));
            }
        }
    }
    let n = groups.len();
    let rings: Vec<Vec<P2>> =
        (0..params.len()).map(|pi| groups.iter().map(|(t, own)| own[pi].map(|vi| params[pi].pts[vi]).unwrap_or_else(|| params[pi].at(*t))).collect()).collect();
    let perimeter = |p: &Vec<P2>| (0..p.len()).map(|k| m::hypot(p[(k + 1) % p.len()][0] - p[k][0], p[(k + 1) % p.len()][1] - p[k][1])).sum::<f64>();
    // Rows between the profiles, at most four times as far apart as the
    // vertices around a profile: the side then has short facets that follow
    // the ruled surface between two profiles, instead of long slivers that
    // fold along their diagonals (and shade as streaks). Where every side
    // facet between two profiles is flat (corresponding edges parallel, as
    // in a prism or a frustum), no rows are needed.
    let mut rows: Vec<(Vec<P2>, f64)> = Vec::new();
    for i in 0..rings.len() {
        if i > 0 {
            let (a, b) = (&rings[i - 1], &rings[i]);
            let flat = (0..n).all(|k| {
                let k2 = (k + 1) % n;
                let da = [a[k2][0] - a[k][0], a[k2][1] - a[k][1]];
                let db = [b[k2][0] - b[k][0], b[k2][1] - b[k][1]];
                (da[0] * db[1] - da[1] * db[0]).abs() <= 1e-12 * m::hypot(da[0], da[1]) * m::hypot(db[0], db[1])
            });
            let spacing = (perimeter(&outlines[i - 1]).min(perimeter(&outlines[i])) / nmax as f64).max(1e-12);
            let dz = zs[i] - zs[i - 1];
            let extra = if flat { 1 } else { (m::ceil(dz / (4.0 * spacing)) as usize).clamp(1, 256) };
            for j in 1..extra {
                let t = j as f64 / extra as f64;
                let row = (0..n).map(|k| [a[k][0] + (b[k][0] - a[k][0]) * t, a[k][1] + (b[k][1] - a[k][1]) * t]).collect();
                rows.push((row, zs[i - 1] + dz * t));
            }
        }
        rows.push((rings[i].clone(), zs[i]));
    }
    let mut out = Mesh::new();
    for (r, z) in &rows {
        for q in r {
            out.pos.push([q[0], q[1], *z]);
        }
    }
    for r in 0..rows.len() - 1 {
        for k in 0..n {
            let k2 = (k + 1) % n;
            let (a, b, c, d) = ((r * n + k) as u32, (r * n + k2) as u32, ((r + 1) * n + k2) as u32, ((r + 1) * n + k) as u32);
            out.tri.push([a, b, c]);
            out.tri.push([a, c, d]);
        }
    }
    // Caps: the profile's own outline, triangulated, with the points added
    // on its edges fanned in (a plain triangulation of the ring would make
    // slivers out of nearly collinear points).
    for (pi, ri, flip) in [(0usize, 0usize, true), (rings.len() - 1, rows.len() - 1, false)] {
        let own: Vec<usize> = (0..n).filter(|&k| groups[k].1[pi].is_some()).collect();
        let (extra, tris) = cap(&rows[ri].0, &own)?;
        let off = (ri * n) as u32;
        let base = out.pos.len() as u32;
        for q in &extra {
            out.pos.push([q[0], q[1], rows[ri].1]);
        }
        let id = |k: usize| if k < n { off + k as u32 } else { base + (k - n) as u32 };
        for t in tris {
            if flip {
                out.tri.push([id(t[0]), id(t[2]), id(t[1])]);
            } else {
                out.tri.push([id(t[0]), id(t[1]), id(t[2])]);
            }
        }
    }
    if crate::selfx::self_intersections(&out, 1) > 0 {
        return Err("the loft intersects itself (profiles twist too much between layers)".into());
    }
    Ok(out)
}

/// Triangulate a CCW ring whose corners are the ring indices `own` (the
/// other points lie on the straight edges between them). Returns extra
/// points (indexed from `ring.len()`) and triangles: each triangle of the
/// corners takes the points on one of its edges as a fan from the opposite
/// corner, or, when several of its edges carry points, a fan around its
/// centroid.
fn cap(ring: &[P2], own: &[usize]) -> Result<(Vec<P2>, Vec<[usize; 3]>), String> {
    let (n, m) = (ring.len(), own.len());
    let corners: Vec<P2> = own.iter().map(|&k| ring[k]).collect();
    let mut extra = Vec::new();
    let mut out = Vec::new();
    // Ring indices from corner i to the next corner, both included.
    let side = |i: usize| -> Vec<usize> {
        let (a, b) = (own[i], own[(i + 1) % m]);
        let mut v = vec![a];
        let mut k = a;
        while k != b {
            k = (k + 1) % n;
            v.push(k);
        }
        v
    };
    for t in poly2d::triangulate(&corners)? {
        let t = t.map(|x| x as usize);
        // The triangle's edges, with the points on those that are edges of
        // the outline.
        let edges: Vec<Vec<usize>> = (0..3)
            .map(|e| {
                let (x, y) = (t[e], t[(e + 1) % 3]);
                if y == (x + 1) % m {
                    side(x)
                } else {
                    vec![own[x], own[y]]
                }
            })
            .collect();
        let busy: Vec<usize> = (0..3).filter(|&e| edges[e].len() > 2).collect();
        match busy.len() {
            0 => out.push([own[t[0]], own[t[1]], own[t[2]]]),
            1 => {
                let apex = own[t[(busy[0] + 2) % 3]];
                for w in edges[busy[0]].windows(2) {
                    out.push([w[0], w[1], apex]);
                }
            }
            _ => {
                let (a, b, c) = (corners[t[0]], corners[t[1]], corners[t[2]]);
                extra.push([(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0]);
                let centre = n + extra.len() - 1;
                for e in &edges {
                    for w in e.windows(2) {
                        out.push([w[0], w[1], centre]);
                    }
                }
            }
        }
    }
    Ok((extra, out))
}

// ------------------------------------------------------------ decimation

#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn plane(n: V3, d: f64, w: f64) -> Quadric {
        let (a, b, c) = (n[0], n[1], n[2]);
        Quadric([a * a * w, a * b * w, a * c * w, a * d * w, b * b * w, b * c * w, b * d * w, c * c * w, c * d * w, d * d * w])
    }
    fn add(&self, o: &Quadric) -> Quadric {
        let mut r = [0.0; 10];
        for i in 0..10 {
            r[i] = self.0[i] + o.0[i];
        }
        Quadric(r)
    }
    fn err(&self, p: V3) -> f64 {
        let q = &self.0;
        let (x, y, z) = (p[0], p[1], p[2]);
        q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9]
    }
}

#[derive(PartialEq)]
struct Cand(f64, u32, u32, u64);
impl Eq for Cand {}
impl PartialOrd for Cand {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Cand {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        // Min-heap on cost, ties broken by edge ids for determinism.
        o.0.partial_cmp(&self.0).unwrap_or(std::cmp::Ordering::Equal).then(o.1.cmp(&self.1)).then(o.2.cmp(&self.2))
    }
}

fn neigh(tri: &[[u32; 3]], ts: &[u32], x: u32) -> Vec<u32> {
    let mut s: Vec<u32> = ts.iter().flat_map(|&i| tri[i as usize]).filter(|&y| y != x).collect();
    s.sort_unstable();
    s.dedup();
    s
}

/// Quadric-error edge-collapse simplification to about `target` triangles.
/// Keeps the mesh a closed, consistently oriented manifold.
pub fn decimate(mesh: &Mesh, target: usize) -> Mesh {
    collapse_edges(mesh, target, f64::INFINITY)
}

/// Error-bounded simplification: collapse edges while every original
/// triangle plane stays within `tol` of the simplified surface near it (the
/// sum of squared distances to the planes merged into a vertex is at most
/// `tol^2`) and no remaining triangle turns by more than about 25 degrees.
/// The result is a closed, consistently oriented manifold; if the
/// simplified mesh would intersect itself, the input is returned unchanged.
pub fn simplify_within(mesh: &Mesh, tol: f64) -> Mesh {
    let out = collapse_edges(mesh, 0, tol * tol);
    if out.tri.len() == mesh.tri.len() || crate::selfx::self_intersections(&out, 1) > 0 {
        return mesh.clone();
    }
    out
}

fn collapse_edges(mesh: &Mesh, target: usize, max_err: f64) -> Mesh {
    let bounded = max_err.is_finite();
    let min_turn = if bounded { 0.9 } else { 0.5 };
    let nv = mesh.pos.len();
    let mut pos = mesh.pos.clone();
    let mut tri = mesh.tri.clone();
    let mut alive = vec![true; tri.len()];
    let mut vt: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for (i, t) in tri.iter().enumerate() {
        for &x in t {
            vt[x as usize].push(i as u32);
        }
    }
    let mut q = vec![Quadric::default(); nv];
    for t in &tri {
        let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let ar = len(n);
        if ar == 0.0 {
            continue;
        }
        let n = scale(n, 1.0 / ar);
        let qq = Quadric::plane(n, -dot(n, a), if bounded { 1.0 } else { ar });
        for &x in t {
            q[x as usize] = q[x as usize].add(&qq);
        }
    }
    let mut version = vec![0u64; nv];
    let mut heap = std::collections::BinaryHeap::new();
    let push = |heap: &mut std::collections::BinaryHeap<Cand>, q: &Vec<Quadric>, pos: &Vec<V3>, version: &Vec<u64>, a: u32, b: u32| {
        let qq = q[a as usize].add(&q[b as usize]);
        let mid = scale(add(pos[a as usize], pos[b as usize]), 0.5);
        let (ea, eb, em) = (qq.err(pos[a as usize]), qq.err(pos[b as usize]), qq.err(mid));
        let c = ea.min(eb).min(em);
        heap.push(Cand(c, a, b, version[a as usize] + version[b as usize]));
    };
    let mut seen = crate::util::set();
    for t in &tri {
        for k in 0..3 {
            let e = ekey(t[k], t[(k + 1) % 3]);
            if seen.insert(e) {
                push(&mut heap, &q, &pos, &version, e.0, e.1);
            }
        }
    }
    let mut count = tri.len();
    let tris_of = |vt: &Vec<Vec<u32>>, alive: &Vec<bool>, tri: &Vec<[u32; 3]>, x: u32| -> Vec<u32> {
        let mut r: Vec<u32> = vt[x as usize].iter().copied().filter(|&i| alive[i as usize] && tri[i as usize].contains(&x)).collect();
        r.sort_unstable();
        r.dedup();
        r
    };
    while count > target {
        let Some(Cand(_, a, b, ver)) = heap.pop() else { break };
        if ver != version[a as usize] + version[b as usize] {
            continue;
        }
        let ta = tris_of(&vt, &alive, &tri, a);
        let tb = tris_of(&vt, &alive, &tri, b);
        let shared: Vec<u32> = ta.iter().copied().filter(|t| tb.contains(t)).collect();
        if shared.len() != 2 {
            continue;
        }
        // Link condition.
        let (na, nbv) = (neigh(&tri, &ta, a), neigh(&tri, &tb, b));
        let common: Vec<u32> = na.iter().copied().filter(|x| nbv.binary_search(x).is_ok()).collect();
        if common.len() != 2 || na.len() < 3 || nbv.len() < 3 {
            continue;
        }
        let qq = q[a as usize].add(&q[b as usize]);
        let mid = scale(add(pos[a as usize], pos[b as usize]), 0.5);
        let cands = [pos[a as usize], pos[b as usize], mid];
        let best = cands.iter().copied().min_by(|x, y| qq.err(*x).partial_cmp(&qq.err(*y)).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
        if bounded && qq.err(best) > max_err {
            // The heap is ordered by cost: every later candidate costs more.
            break;
        }
        // Normal flip test on the triangles that remain.
        let mut ok = true;
        for &t in ta.iter().chain(tb.iter()) {
            if shared.contains(&t) {
                continue;
            }
            let tr = tri[t as usize];
            let old = cross(sub(pos[tr[1] as usize], pos[tr[0] as usize]), sub(pos[tr[2] as usize], pos[tr[0] as usize]));
            let p = |x: u32| if x == a || x == b { best } else { pos[x as usize] };
            let nw = cross(sub(p(tr[1]), p(tr[0])), sub(p(tr[2]), p(tr[0])));
            if dot(old, nw) <= 0.0 || len(nw) < 1e-12 * len(old) {
                ok = false;
                break;
            }
            let nn = normalize(nw);
            if dot(normalize(old), nn) < min_turn {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        for &t in &shared {
            alive[t as usize] = false;
        }
        count -= 2;
        for &t in &tb {
            if !alive[t as usize] {
                continue;
            }
            for x in tri[t as usize].iter_mut() {
                if *x == b {
                    *x = a;
                }
            }
            vt[a as usize].push(t);
        }
        pos[a as usize] = best;
        q[a as usize] = qq;
        version[a as usize] += 1;
        version[b as usize] += 1;
        let around = tris_of(&vt, &alive, &tri, a);
        for &y in &neigh(&tri, &around, a) {
            push(&mut heap, &q, &pos, &version, a.min(y), a.max(y));
        }
    }
    let mut out = Mesh { pos, tri: tri.into_iter().zip(alive).filter(|(_, a)| *a).map(|(t, _)| t).collect() };
    out.compact();
    out
}

// ------------------------------------------------------------ repair

/// Weld, drop degenerate faces, make orientation consistent and outward, and
/// close small holes. Returns the mesh and a list of what was changed.
pub fn repair(mesh: &Mesh) -> (Mesh, Vec<String>) {
    let mut notes = Vec::new();
    let mut m = mesh.clone();
    let nan = m.pos.iter().any(|p| p.iter().any(|c| !c.is_finite()));
    if nan {
        let before = m.tri.len();
        let pos = m.pos.clone();
        m.tri.retain(|t| t.iter().all(|&i| pos[i as usize].iter().all(|c| c.is_finite())));
        notes.push(format!("removed {} triangles with invalid coordinates", before - m.tri.len()));
    }
    let nv0 = m.pos.len();
    m.weld_exact();
    m.compact();
    if m.pos.len() < nv0 {
        notes.push(format!("welded {} duplicate vertices", nv0 - m.pos.len()));
    }
    // Degenerate and duplicate triangles.
    let before = m.tri.len();
    let mut seen = crate::util::set();
    let pos = m.pos.clone();
    m.tri.retain(|t| {
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            return false;
        }
        let a = len(cross(sub(pos[t[1] as usize], pos[t[0] as usize]), sub(pos[t[2] as usize], pos[t[0] as usize])));
        if a == 0.0 {
            return false;
        }
        let mut k = *t;
        k.sort_unstable();
        seen.insert(k)
    });
    if m.tri.len() < before {
        notes.push(format!("removed {} degenerate or duplicate triangles", before - m.tri.len()));
    }
    // Consistent orientation by flood fill over manifold edges.
    let mut et: FxHashMap<(u32, u32), Vec<u32>> = map_cap(m.tri.len() * 2);
    for (i, t) in m.tri.iter().enumerate() {
        for k in 0..3 {
            et.entry(ekey(t[k], t[(k + 1) % 3])).or_default().push(i as u32);
        }
    }
    let mut done = vec![false; m.tri.len()];
    let mut flipped = 0;
    for s in 0..m.tri.len() {
        if done[s] {
            continue;
        }
        done[s] = true;
        let mut stack = vec![s];
        while let Some(t) = stack.pop() {
            let tr = m.tri[t];
            for k in 0..3 {
                let (a, b) = (tr[k], tr[(k + 1) % 3]);
                let l = &et[&ekey(a, b)];
                if l.len() != 2 {
                    continue;
                }
                let o = if l[0] as usize == t { l[1] } else { l[0] } as usize;
                if done[o] {
                    continue;
                }
                let ot = m.tri[o];
                let same = (0..3).any(|j| ot[j] == a && ot[(j + 1) % 3] == b);
                if same {
                    m.tri[o] = [ot[0], ot[2], ot[1]];
                    flipped += 1;
                }
                done[o] = true;
                stack.push(o);
            }
        }
    }
    if flipped > 0 {
        notes.push(format!("flipped {} triangles to make the orientation consistent", flipped));
    }
    // Fill holes (boundary loops) with fans around a new centre vertex.
    let mut next: FxHashMap<u32, u32> = map();
    for t in &m.tri {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if et[&ekey(a, b)].len() == 1 {
                next.insert(b, a);
            }
        }
    }
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut used = crate::util::set();
    let mut holes = 0;
    for s in starts {
        if used.contains(&s) {
            continue;
        }
        let mut l = vec![s];
        used.insert(s);
        let mut c = next[&s];
        let mut ok = true;
        while c != s {
            if !used.insert(c) || l.len() > next.len() {
                ok = false;
                break;
            }
            l.push(c);
            match next.get(&c) {
                Some(&x) => c = x,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || l.len() < 3 {
            continue;
        }
        let cen = scale(l.iter().fold([0.0; 3], |s, &i| add(s, m.pos[i as usize])), 1.0 / l.len() as f64);
        m.pos.push(cen);
        let ci = (m.pos.len() - 1) as u32;
        for k in 0..l.len() {
            m.tri.push([l[k], l[(k + 1) % l.len()], ci]);
        }
        holes += 1;
    }
    if holes > 0 {
        notes.push(format!("closed {} holes", holes));
    }
    // Outward orientation per component.
    let comps = m.split_components();
    if comps.len() > 1 || m.volume() < 0.0 {
        let mut out = Mesh::new();
        let mut fixed = 0;
        for c in comps {
            if c.volume() < 0.0 {
                out.append(&c.flipped());
                fixed += 1;
            } else {
                out.append(&c);
            }
        }
        if fixed > 0 {
            notes.push(format!("turned {} inside-out shells right side out", fixed));
        }
        m = out;
    }
    (m, notes)
}

// ------------------------------------------------------------ queries

fn seg_seg_dist(p1: V3, q1: V3, p2: V3, q2: V3) -> f64 {
    let d1 = sub(q1, p1);
    let d2 = sub(q2, p2);
    let r = sub(p1, p2);
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (s, t);
    if a <= 1e-300 && e <= 1e-300 {
        return len(r);
    }
    if a <= 1e-300 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 1e-300 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let den = a * e - b * b;
            let mut s0 = if den > 0.0 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    len(sub(add(p1, scale(d1, s)), add(p2, scale(d2, t))))
}

fn point_tri_dist(p: V3, a: V3, b: V3, c: V3) -> f64 {
    let n = cross(sub(b, a), sub(c, a));
    let nl = len(n);
    if nl > 0.0 {
        let n = scale(n, 1.0 / nl);
        let d = dot(sub(p, a), n);
        let q = sub(p, scale(n, d));
        let inside = dot(cross(sub(b, a), sub(q, a)), n) >= 0.0 && dot(cross(sub(c, b), sub(q, b)), n) >= 0.0 && dot(cross(sub(a, c), sub(q, c)), n) >= 0.0;
        if inside {
            return d.abs();
        }
    }
    seg_seg_dist(p, p, a, b).min(seg_seg_dist(p, p, b, c)).min(seg_seg_dist(p, p, c, a))
}

fn seg_hits_tri(p: V3, q: V3, a: V3, b: V3, c: V3) -> bool {
    let n = cross(sub(b, a), sub(c, a));
    let (dp, dq) = (dot(sub(p, a), n), dot(sub(q, a), n));
    if (dp > 0.0 && dq > 0.0) || (dp < 0.0 && dq < 0.0) || dp == dq {
        return false;
    }
    let t = dp / (dp - dq);
    let x = add(p, scale(sub(q, p), t));
    dot(cross(sub(b, a), sub(x, a)), n) >= 0.0 && dot(cross(sub(c, b), sub(x, b)), n) >= 0.0 && dot(cross(sub(a, c), sub(x, c)), n) >= 0.0
}

fn tri_tri_dist(t1: [V3; 3], t2: [V3; 3]) -> f64 {
    for k in 0..3 {
        if seg_hits_tri(t1[k], t1[(k + 1) % 3], t2[0], t2[1], t2[2]) || seg_hits_tri(t2[k], t2[(k + 1) % 3], t1[0], t1[1], t1[2]) {
            return 0.0;
        }
    }
    let mut d = f64::INFINITY;
    for k in 0..3 {
        d = d.min(point_tri_dist(t1[k], t2[0], t2[1], t2[2]));
        d = d.min(point_tri_dist(t2[k], t1[0], t1[1], t1[2]));
        for j in 0..3 {
            d = d.min(seg_seg_dist(t1[k], t1[(k + 1) % 3], t2[j], t2[(j + 1) % 3]));
        }
    }
    d
}

/// Smallest distance between two solids; 0 when they touch or overlap.
pub fn clearance(a: &Mesh, b: &Mesh) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    // Nested solids overlap even when the surfaces do not meet.
    let da = crate::sdf::MeshDist::new(a);
    let db = crate::sdf::MeshDist::new(b);
    if db.signed_distance(a.pos[0]) < 0.0 || da.signed_distance(b.pos[0]) < 0.0 {
        return 0.0;
    }
    let tri = |me: &Mesh, i: usize| -> [V3; 3] { me.tri[i].map(|x| me.pos[x as usize]) };
    let boxes: Vec<([f64; 3], [f64; 3])> = (0..b.tri.len())
        .map(|i| {
            let t = tri(b, i);
            let mut bx = Bbox::empty();
            for p in t {
                bx.add(p);
            }
            (bx.min, bx.max)
        })
        .collect();
    let bvh = Bvh::build(&boxes);
    let mut best = a.pos.iter().map(|p| db.signed_distance(*p).abs()).fold(f64::INFINITY, f64::min);
    let mut cand = Vec::new();
    for i in 0..a.tri.len() {
        let t = tri(a, i);
        let mut bx = Bbox::empty();
        for p in t {
            bx.add(p);
        }
        let lo = sub(bx.min, [best; 3]);
        let hi = add(bx.max, [best; 3]);
        cand.clear();
        bvh.query(&lo, &hi, &mut cand);
        for &j in &cand {
            let d = tri_tri_dist(t, tri(b, j as usize));
            if d < best {
                best = d;
                if best == 0.0 {
                    return 0.0;
                }
            }
        }
    }
    best
}

pub struct Section {
    pub area: f64,
    pub perimeter: f64,
    pub loops: usize,
}

/// Cross-section of a closed mesh with the plane `axis = c`.
pub fn section(mesh: &Mesh, axis: usize, c: f64) -> Section {
    let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
    let above = |p: &V3| p[axis] >= c;
    let mut segs: Vec<((u32, u32), (u32, u32))> = Vec::new();
    let mut pts: FxHashMap<(u32, u32), P2> = map();
    let mut e = [0.0; 3];
    e[axis] = 1.0;
    let mut area2 = 0.0;
    let mut per = 0.0;
    for t in &mesh.tri {
        let ups: Vec<bool> = t.iter().map(|&v| above(&mesh.pos[v as usize])).collect();
        let n_up = ups.iter().filter(|x| **x).count();
        if n_up == 0 || n_up == 3 {
            continue;
        }
        let mut cuts = Vec::new();
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if ups[k] != ups[(k + 1) % 3] {
                let key = ekey(a, b);
                let (pa, pb) = (mesh.pos[key.0 as usize], mesh.pos[key.1 as usize]);
                let tt = (c - pa[axis]) / (pb[axis] - pa[axis]);
                let q = crate::math::lerp(pa, pb, tt);
                pts.insert(key, [q[i], q[j]]);
                cuts.push(key);
            }
        }
        if cuts.len() != 2 {
            continue;
        }
        let n = mesh.tri_normal(t);
        let want = cross(e, n);
        let (p0, p1) = (pts[&cuts[0]], pts[&cuts[1]]);
        let mut d3 = [0.0; 3];
        d3[i] = p1[0] - p0[0];
        d3[j] = p1[1] - p0[1];
        let (s0, s1) = if dot(d3, want) >= 0.0 { (cuts[0], cuts[1]) } else { (cuts[1], cuts[0]) };
        let (a, b) = (pts[&s0], pts[&s1]);
        area2 += a[0] * b[1] - a[1] * b[0];
        per += m::hypot(b[0] - a[0], b[1] - a[1]);
        segs.push((s0, s1));
    }
    // Count loops.
    let mut next: FxHashMap<(u32, u32), (u32, u32)> = map();
    for (a, b) in &segs {
        next.insert(*a, *b);
    }
    let mut keys: Vec<(u32, u32)> = next.keys().copied().collect();
    keys.sort_unstable();
    let mut seen = crate::util::set();
    let mut loops = 0;
    for k in keys {
        if seen.contains(&k) {
            continue;
        }
        loops += 1;
        let mut c = k;
        while seen.insert(c) {
            match next.get(&c) {
                Some(&n) => c = n,
                None => break,
            }
        }
    }
    Section { area: (area2 * 0.5).abs(), perimeter: per, loops }
}
