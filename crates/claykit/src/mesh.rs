//! Indexed triangle mesh, measurements and validation.

use crate::math::*;
use crate::util::{ekey, map, map_cap, FxHashMap};

/// An indexed triangle mesh. Closed solids have outward-facing,
/// counter-clockwise triangles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub pos: Vec<V3>,
    pub tri: Vec<[u32; 3]>,
}

/// Result of checking a mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshReport {
    pub vertices: usize,
    pub triangles: usize,
    /// Edges used by only one triangle.
    pub boundary_edges: usize,
    /// Edges used by more than two triangles.
    pub nonmanifold_edges: usize,
    /// Edges whose two triangles traverse them in the same direction.
    pub misoriented_edges: usize,
    /// Vertices whose triangles do not form a single fan.
    pub nonmanifold_vertices: usize,
    /// Non-finite coordinates.
    pub nan: usize,
    /// Triangles with zero area.
    pub degenerate: usize,
    /// Distinct vertices sharing an identical position.
    pub duplicate_positions: usize,
    pub components: usize,
    pub volume: f64,
    pub area: f64,
}

impl MeshReport {
    /// Closed, 2-manifold, consistently oriented and finite.
    pub fn is_solid(&self) -> bool {
        self.boundary_edges == 0 && self.nonmanifold_edges == 0 && self.misoriented_edges == 0 && self.nonmanifold_vertices == 0 && self.nan == 0
    }
    pub fn problems(&self) -> String {
        let mut v = Vec::new();
        if self.boundary_edges > 0 {
            v.push(format!("{} open (boundary) edges", self.boundary_edges));
        }
        if self.nonmanifold_edges > 0 {
            v.push(format!("{} non-manifold edges", self.nonmanifold_edges));
        }
        if self.misoriented_edges > 0 {
            v.push(format!("{} inconsistently oriented edges", self.misoriented_edges));
        }
        if self.nonmanifold_vertices > 0 {
            v.push(format!("{} non-manifold vertices", self.nonmanifold_vertices));
        }
        if self.nan > 0 {
            v.push(format!("{} non-finite coordinates", self.nan));
        }
        v.join(", ")
    }
    /// Genus of a closed orientable surface, summed over components.
    pub fn genus(&self) -> i64 {
        // V - E + F = 2C - 2G  with E = 3F/2 for closed meshes.
        let e = (3 * self.triangles / 2) as i64;
        let chi = self.vertices as i64 - e + self.triangles as i64;
        (2 * self.components as i64 - chi) / 2
    }
}

impl Mesh {
    pub fn new() -> Mesh {
        Mesh::default()
    }
    pub fn is_empty(&self) -> bool {
        self.tri.is_empty()
    }
    pub fn bbox(&self) -> Bbox {
        let mut b = Bbox::empty();
        for t in &self.tri {
            for &i in t {
                b.add(self.pos[i as usize]);
            }
        }
        b
    }
    /// Signed volume (positive for outward-oriented closed meshes).
    pub fn volume(&self) -> f64 {
        // Accumulate relative to a reference point for accuracy.
        let c = if self.pos.is_empty() { [0.0; 3] } else { self.bbox().center() };
        let mut v = 0.0;
        for t in &self.tri {
            let a = sub(self.pos[t[0] as usize], c);
            let b = sub(self.pos[t[1] as usize], c);
            let d = sub(self.pos[t[2] as usize], c);
            v += dot(a, cross(b, d));
        }
        v / 6.0
    }
    pub fn area(&self) -> f64 {
        self.tri.iter().map(|t| self.tri_area(t)).sum()
    }
    pub fn tri_area(&self, t: &[u32; 3]) -> f64 {
        let a = self.pos[t[0] as usize];
        len(cross(sub(self.pos[t[1] as usize], a), sub(self.pos[t[2] as usize], a))) * 0.5
    }
    pub fn tri_normal(&self, t: &[u32; 3]) -> V3 {
        let a = self.pos[t[0] as usize];
        normalize(cross(sub(self.pos[t[1] as usize], a), sub(self.pos[t[2] as usize], a)))
    }
    /// Centroid of the enclosed volume (falls back to the bbox center).
    pub fn centroid(&self) -> V3 {
        let c = self.bbox().center();
        let mut acc = [0.0; 3];
        let mut vol = 0.0;
        for t in &self.tri {
            let a = sub(self.pos[t[0] as usize], c);
            let b = sub(self.pos[t[1] as usize], c);
            let d = sub(self.pos[t[2] as usize], c);
            let v = dot(a, cross(b, d));
            vol += v;
            acc = add(acc, scale(add(add(a, b), d), v));
        }
        if vol.abs() < 1e-300 {
            return c;
        }
        add(c, scale(acc, 1.0 / (4.0 * vol)))
    }
    pub fn transform(&self, x: &Xform) -> Mesh {
        let pos = self.pos.iter().map(|p| x.point(*p)).collect();
        let mut tri = self.tri.clone();
        if x.det() < 0.0 {
            for t in &mut tri {
                t.swap(1, 2);
            }
        }
        Mesh { pos, tri }
    }
    pub fn translate(&self, t: V3) -> Mesh {
        self.transform(&Xform::translate(t))
    }
    pub fn flipped(&self) -> Mesh {
        let mut m = self.clone();
        for t in &mut m.tri {
            t.swap(1, 2);
        }
        m
    }
    /// Append another mesh (no welding).
    pub fn append(&mut self, o: &Mesh) {
        let off = self.pos.len() as u32;
        self.pos.extend_from_slice(&o.pos);
        self.tri.extend(o.tri.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    }
    /// Drop vertices not used by any triangle (keeps first-use order).
    pub fn compact(&mut self) {
        let mut remap = vec![u32::MAX; self.pos.len()];
        let mut pos = Vec::new();
        for t in &mut self.tri {
            for i in t.iter_mut() {
                let r = &mut remap[*i as usize];
                if *r == u32::MAX {
                    *r = pos.len() as u32;
                    pos.push(self.pos[*i as usize]);
                }
                *i = *r;
            }
        }
        self.pos = pos;
    }
    /// Merge vertices with bit-identical positions.
    pub fn weld_exact(&mut self) {
        let mut m: FxHashMap<[u64; 3], u32> = map_cap(self.pos.len());
        let mut remap = Vec::with_capacity(self.pos.len());
        let mut pos = Vec::new();
        for p in &self.pos {
            let k = [norm0(p[0]).to_bits(), norm0(p[1]).to_bits(), norm0(p[2]).to_bits()];
            let id = *m.entry(k).or_insert_with(|| {
                pos.push(*p);
                (pos.len() - 1) as u32
            });
            remap.push(id);
        }
        for t in &mut self.tri {
            for i in t.iter_mut() {
                *i = remap[*i as usize];
            }
        }
        self.pos = pos;
        self.tri.retain(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
    }

    /// Full topological and geometric check.
    pub fn report(&self) -> MeshReport {
        let mut r = MeshReport { vertices: 0, triangles: self.tri.len(), ..Default::default() };
        let mut used = vec![false; self.pos.len()];
        for t in &self.tri {
            for &i in t {
                used[i as usize] = true;
            }
        }
        r.vertices = used.iter().filter(|u| **u).count();
        r.nan = self.pos.iter().zip(&used).filter(|(p, u)| **u && !p.iter().all(|c| c.is_finite())).count();
        // Directed edge counts.
        let mut edges: FxHashMap<(u32, u32), (u32, u32)> = map_cap(self.tri.len() * 2);
        for t in &self.tri {
            for j in 0..3 {
                let a = t[j];
                let b = t[(j + 1) % 3];
                let e = edges.entry(ekey(a, b)).or_insert((0, 0));
                if a < b {
                    e.0 += 1;
                } else {
                    e.1 += 1;
                }
            }
        }
        for &(f, b) in edges.values() {
            let n = f + b;
            if n == 1 {
                r.boundary_edges += 1;
            } else if n > 2 {
                r.nonmanifold_edges += 1;
            } else if f != 1 || b != 1 {
                r.misoriented_edges += 1;
            }
        }
        r.degenerate = self.tri.iter().filter(|t| self.tri_area(t) == 0.0).count();
        // Vertex fans: count fan cycles around each vertex using the "next edge" walk.
        r.nonmanifold_vertices = count_nonmanifold_vertices(self);
        // Duplicate positions among used vertices.
        let mut seen: FxHashMap<[u64; 3], u32> = map_cap(self.pos.len());
        for (i, p) in self.pos.iter().enumerate() {
            if used[i] {
                let k = [norm0(p[0]).to_bits(), norm0(p[1]).to_bits(), norm0(p[2]).to_bits()];
                *seen.entry(k).or_insert(0) += 1;
            }
        }
        r.duplicate_positions = seen.values().filter(|c| **c > 1).map(|c| (*c - 1) as usize).sum();
        r.components = components(self).1;
        r.volume = self.volume();
        r.area = self.area();
        r
    }

    /// Ok if the mesh is a closed, consistently oriented 2-manifold with finite coordinates.
    pub fn validate(&self) -> Result<(), String> {
        let r = self.report();
        if r.is_solid() {
            Ok(())
        } else {
            Err(r.problems())
        }
    }

    /// Split into connected components (by shared edges).
    pub fn split_components(&self) -> Vec<Mesh> {
        let (labels, n) = components(self);
        let mut out: Vec<Mesh> = (0..n).map(|_| Mesh::new()).collect();
        for (t, &l) in self.tri.iter().zip(&labels) {
            out[l as usize].tri.push(*t);
        }
        for m in &mut out {
            m.pos = self.pos.clone();
            m.compact();
        }
        out
    }
}

#[inline]
fn norm0(x: f64) -> f64 {
    if x == 0.0 {
        0.0
    } else {
        x
    }
}

/// Connected components over shared vertices. Returns per-triangle labels and the count.
pub fn components(m: &Mesh) -> (Vec<u32>, usize) {
    let n = m.pos.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for t in &m.tri {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            if a != b {
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                parent[hi as usize] = lo;
            }
        }
    }
    let mut label = map::<u32, u32>();
    let mut out = Vec::with_capacity(m.tri.len());
    for t in &m.tri {
        let r = find(&mut parent, t[0]);
        let l = label.len() as u32;
        let id = *label.entry(r).or_insert(l);
        out.push(id);
    }
    (out, label.len())
}

fn count_nonmanifold_vertices(m: &Mesh) -> usize {
    // For each vertex, link the triangles around it: in triangle (v, a, b) the
    // fan step is a -> b. A manifold vertex has its fan steps forming one chain/cycle.
    let n = m.pos.len();
    let mut start = vec![0u32; n + 1];
    for t in &m.tri {
        for &v in t {
            start[v as usize + 1] += 1;
        }
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut steps = vec![(0u32, 0u32); m.tri.len() * 3];
    for t in &m.tri {
        for j in 0..3 {
            let v = t[j] as usize;
            let a = t[(j + 1) % 3];
            let b = t[(j + 2) % 3];
            steps[fill[v] as usize] = (a, b);
            fill[v] += 1;
        }
    }
    let mut bad = 0;
    let mut local: FxHashMap<u32, u32> = map();
    for v in 0..n {
        let s = &steps[start[v] as usize..start[v + 1] as usize];
        if s.len() < 3 {
            if !s.is_empty() {
                bad += 1;
            }
            continue;
        }
        local.clear();
        let mut ok = true;
        for &(a, b) in s {
            if local.insert(a, b).is_some() {
                ok = false;
                break;
            }
        }
        if !ok {
            // Non-manifold edges are reported separately; count the vertex too.
            bad += 1;
            continue;
        }
        // Walk from the chain head (or anywhere on a cycle); it must cover all steps.
        let mut heads = s.iter().filter(|(a, _)| !s.iter().any(|(_, b)| b == a));
        let first = match (heads.next(), heads.next()) {
            (None, _) => s[0].0,
            (Some(h), None) => h.0,
            _ => {
                bad += 1;
                continue;
            }
        };
        let mut cur = first;
        let mut count = 0;
        while let Some(&nx) = local.get(&cur) {
            count += 1;
            cur = nx;
            if cur == first || count > s.len() {
                break;
            }
        }
        if count != s.len() {
            bad += 1;
        }
    }
    bad
}
