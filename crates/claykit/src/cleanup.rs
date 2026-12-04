//! Topology-preserving cleanup of meshes on the integer grid:
//! collapse zero-length edges, flip away zero-area "cap" triangles, and split
//! non-manifold vertices/edges of touching sheets.

use crate::util::{ekey, map, map_cap, FxHashMap};

fn coll(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3]) -> bool {
    let ba = [(b[0] - a[0]) as i128, (b[1] - a[1]) as i128, (b[2] - a[2]) as i128];
    let ca = [(c[0] - a[0]) as i128, (c[1] - a[1]) as i128, (c[2] - a[2]) as i128];
    ba[1] * ca[2] - ba[2] * ca[1] == 0 && ba[2] * ca[0] - ba[0] * ca[2] == 0 && ba[0] * ca[1] - ba[1] * ca[0] == 0
}

/// Is `c` strictly between `a` and `b` (given collinear)?
fn between(a: &[i64; 3], b: &[i64; 3], c: &[i64; 3]) -> bool {
    let d: i128 = (0..3).map(|k| (c[k] - a[k]) as i128 * (b[k] - a[k]) as i128).sum();
    let l: i128 = (0..3).map(|k| (b[k] - a[k]) as i128 * (b[k] - a[k]) as i128).sum();
    d > 0 && d < l
}

/// Remove degenerate triangles while keeping a closed manifold closed and
/// manifold. Returns the number of zero-area triangles that remain.
pub fn fix_degenerate(v: &[[i64; 3]], t: &mut Vec<[u32; 3]>) -> usize {
    for _pass in 0..64 {
        let mut changed = false;
        // Directed edge -> triangle.
        let mut emap: FxHashMap<(u32, u32), u32> = map_cap(t.len() * 3);
        for (i, tr) in t.iter().enumerate() {
            for j in 0..3 {
                emap.insert((tr[j], tr[(j + 1) % 3]), i as u32);
            }
        }
        let mut dead = vec![false; t.len()];
        let mut dirty: FxHashMap<u32, ()> = map();
        // Vertex -> triangles.
        let mut vt: FxHashMap<u32, Vec<u32>> = map();
        for (i, tr) in t.iter().enumerate() {
            for &x in tr {
                vt.entry(x).or_default().push(i as u32);
            }
        }
        let mut replace: FxHashMap<u32, u32> = map();
        let n = t.len();
        for i in 0..n {
            if dead[i] {
                continue;
            }
            let tr = t[i];
            if tr.iter().any(|x| dirty.contains_key(x)) {
                continue;
            }
            let p = [&v[tr[0] as usize], &v[tr[1] as usize], &v[tr[2] as usize]];
            if !coll(p[0], p[1], p[2]) {
                continue;
            }
            // Zero-length edge?
            let mut done = false;
            for j in 0..3 {
                let (a, b) = (tr[j], tr[(j + 1) % 3]);
                if v[a as usize] != v[b as usize] {
                    continue;
                }
                // Link condition: common neighbours of a and b are exactly the two apexes.
                let other = match emap.get(&(b, a)) {
                    Some(&o) => o,
                    None => continue,
                };
                if dead[other as usize] {
                    continue;
                }
                let apex1 = tr[(j + 2) % 3];
                let ot = t[other as usize];
                let apex2 = ot.iter().copied().find(|&x| x != a && x != b).unwrap();
                if apex1 == apex2 {
                    continue;
                }
                let nb = |x: u32| -> Vec<u32> {
                    let mut s: Vec<u32> = vt[&x].iter().flat_map(|&ti| t[ti as usize]).filter(|&y| y != x).collect();
                    s.sort_unstable();
                    s.dedup();
                    s
                };
                let na = nb(a);
                let nbv = nb(b);
                let common: Vec<u32> = na.iter().copied().filter(|x| nbv.binary_search(x).is_ok()).collect();
                let mut want = vec![apex1, apex2];
                want.sort_unstable();
                if common != want {
                    continue;
                }
                if vt[&a].iter().chain(vt[&b].iter()).any(|&ti| dead[ti as usize] && ti != i as u32 && ti != other) {
                    continue;
                }
                // Collapse b into a.
                dead[i] = true;
                dead[other as usize] = true;
                replace.insert(b, a);
                for x in na.iter().chain(nbv.iter()).chain([a, b].iter()) {
                    dirty.insert(*x, ());
                }
                changed = true;
                done = true;
                break;
            }
            if done {
                continue;
            }
            // Cap: one vertex strictly between the other two. Flip the long edge.
            for j in 0..3 {
                let (a, b, c) = (tr[j], tr[(j + 1) % 3], tr[(j + 2) % 3]);
                if !between(&v[a as usize], &v[b as usize], &v[c as usize]) {
                    continue;
                }
                let other = match emap.get(&(b, a)) {
                    Some(&o) => o,
                    None => break,
                };
                if dead[other as usize] {
                    break;
                }
                let ot = t[other as usize];
                if ot.iter().any(|x| dirty.contains_key(x)) {
                    break;
                }
                let d = ot.iter().copied().find(|&x| x != a && x != b).unwrap();
                if d == c || emap.contains_key(&(c, d)) || emap.contains_key(&(d, c)) {
                    break;
                }
                // (a,b,c) + (b,a,d) -> (b,c,d) + (c,a,d)
                t[i] = [b, c, d];
                t[other as usize] = [c, a, d];
                for x in [a, b, c, d] {
                    dirty.insert(x, ());
                }
                changed = true;
                break;
            }
        }
        if !replace.is_empty() {
            for tr in t.iter_mut() {
                for x in tr.iter_mut() {
                    while let Some(&r) = replace.get(x) {
                        *x = r;
                    }
                }
            }
        }
        let mut k = 0;
        t.retain(|_| {
            k += 1;
            !dead[k - 1]
        });
        if !changed {
            break;
        }
    }
    t.iter().filter(|tr| coll(&v[tr[0] as usize], &v[tr[1] as usize], &v[tr[2] as usize])).count()
}

/// Radial order callback: given edge (u, v) and the third vertices of the
/// triangles around it, return their indices sorted by angle around u->v
/// (right-hand rule), or None if the order cannot be decided.
pub type RadialOrder<'a> = &'a dyn Fn(u32, u32, &[u32]) -> Option<Vec<usize>>;

/// Make the triangle set a combinatorial 2-manifold by giving each fan of a
/// non-manifold vertex its own vertex copy.
///
/// Triangles around a non-manifold edge are first paired geometrically so that
/// each pair bounds one wedge of solid. Where that leaves a pinch that vertex
/// copies cannot separate (a sheet touching itself along a line), the edge is
/// re-paired by `origin` (which operand the triangle came from), which keeps the
/// two operands' sheets apart: the same result as shrinking the touching
/// operand by an infinitesimal amount.
/// Returns, for each output vertex, the input vertex it copies.
pub fn split_nonmanifold(nv: usize, t: &mut [[u32; 3]], order: RadialOrder, origin: &[u8]) -> Result<Vec<u32>, String> {
    let mut groups: FxHashMap<(u32, u32), Vec<(u32, u8)>> = map_cap(t.len() * 2);
    for (i, tr) in t.iter().enumerate() {
        for j in 0..3 {
            groups.entry(ekey(tr[j], tr[(j + 1) % 3])).or_default().push((i as u32, j as u8));
        }
    }
    let mut keys: Vec<_> = groups.keys().copied().collect();
    keys.sort_unstable();
    let mut bad_keys: Vec<(u32, u32)> = Vec::new();
    for &k in &keys {
        let n = groups[&k].len();
        if n % 2 == 1 {
            return Err("open edge in result".into());
        }
        if n > 2 {
            bad_keys.push(k);
        }
    }
    let orig = t.to_vec();
    let mut use_origin: FxHashMap<(u32, u32), bool> = map();
    for attempt in 0..2 {
        let mut twin: Vec<u32> = vec![u32::MAX; t.len() * 3];
        let link = |twin: &mut Vec<u32>, a: (u32, u8), b: (u32, u8)| {
            twin[a.0 as usize * 3 + a.1 as usize] = b.0 * 3 + b.1 as u32;
            twin[b.0 as usize * 3 + b.1 as usize] = a.0 * 3 + a.1 as u32;
        };
        for &k in &keys {
            let hs = &groups[&k];
            if hs.len() == 2 {
                link(&mut twin, hs[0], hs[1]);
                continue;
            }
            let fwd = |h: &(u32, u8)| orig[h.0 as usize][h.1 as usize] == k.0;
            if use_origin.get(&k).copied().unwrap_or(false) {
                let mut f: Vec<(u32, u8)> = hs.iter().copied().filter(|h| fwd(h)).collect();
                let mut b: Vec<(u32, u8)> = hs.iter().copied().filter(|h| !fwd(h)).collect();
                if f.len() != b.len() {
                    return Err("inconsistently oriented non-manifold edge".into());
                }
                while let Some(x) = f.pop() {
                    let o = origin[x.0 as usize];
                    let pos = b.iter().position(|y| origin[y.0 as usize] == o).ok_or("cannot separate touching sheets")?;
                    let y = b.remove(pos);
                    link(&mut twin, x, y);
                }
                continue;
            }
            let thirds: Vec<u32> = hs.iter().map(|h| orig[h.0 as usize][(h.1 as usize + 2) % 3]).collect();
            let ord = order(k.0, k.1, &thirds).ok_or("cannot order faces around a non-manifold edge")?;
            let n = ord.len();
            for i in 0..n {
                let h = hs[ord[i]];
                if fwd(&h) {
                    continue;
                }
                let g = hs[ord[(i + 1) % n]];
                if !fwd(&g) {
                    return Err("inconsistently oriented non-manifold edge".into());
                }
                link(&mut twin, h, g);
            }
        }
        let mut tt = orig.clone();
        let src = split_by_fans(nv, &mut tt, &twin);
        // Any edge still shared by more than two triangles?
        let mut cnt: FxHashMap<(u32, u32), u32> = map_cap(tt.len() * 2);
        for tr in &tt {
            for j in 0..3 {
                *cnt.entry(ekey(tr[j], tr[(j + 1) % 3])).or_insert(0) += 1;
            }
        }
        let mut still: Vec<(u32, u32)> = Vec::new();
        for (k, &c) in cnt.iter() {
            if c > 2 {
                still.push(ekey(src[k.0 as usize], src[k.1 as usize]));
            }
        }
        if still.is_empty() {
            t.copy_from_slice(&tt);
            return Ok(src);
        }
        if attempt == 1 || bad_keys.is_empty() {
            break;
        }
        for k in still {
            use_origin.insert(k, true);
        }
    }
    Err("result touches itself along an edge in a way that has no manifold representation".into())
}

/// Give each fan (connected through `twin` links) of each vertex its own copy.
fn split_by_fans(nv: usize, t: &mut [[u32; 3]], twin: &[u32]) -> Vec<u32> {
    let nc = t.len() * 3;
    let mut parent: Vec<u32> = (0..nc as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    fn unite(p: &mut [u32], a: u32, b: u32) {
        let (ra, rb) = (find(p, a), find(p, b));
        if ra != rb {
            p[ra.max(rb) as usize] = ra.min(rb);
        }
    }
    for h in 0..nc as u32 {
        let tw = twin[h as usize];
        if tw == u32::MAX {
            continue;
        }
        let (ti, j) = (h / 3, h % 3);
        let (ti2, j2) = (tw / 3, tw % 3);
        unite(&mut parent, ti * 3 + j, ti2 * 3 + (j2 + 1) % 3);
        unite(&mut parent, ti * 3 + (j + 1) % 3, ti2 * 3 + j2);
    }
    let mut src: Vec<u32> = (0..nv as u32).collect();
    let mut seen: Vec<bool> = vec![false; nv];
    let mut root_vertex: FxHashMap<u32, u32> = map();
    for ti in 0..t.len() {
        for c in 0..3 {
            let v = t[ti][c];
            let r = find(&mut parent, (ti * 3 + c) as u32);
            let id = match root_vertex.get(&r) {
                Some(&x) => x,
                None => {
                    let id = if !seen[v as usize] {
                        seen[v as usize] = true;
                        v
                    } else {
                        src.push(v);
                        (src.len() - 1) as u32
                    };
                    root_vertex.insert(r, id);
                    id
                }
            };
            t[ti][c] = id;
        }
    }
    src
}
