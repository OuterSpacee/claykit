//! Dimensioned orthographic drawing as SVG: front, top and right views in
//! third-angle layout with visible and hidden edges, overall dimensions and
//! diameter callouts for round holes and bosses.

use crate::lang::Model;
use crate::math::{dot, m, normalize, Bbox, V3};
use crate::mesh::Mesh;
use crate::util::{ekey, map_cap, FxHashMap};

#[derive(Clone, Copy)]
enum Ax {
    Front,
    Top,
    Right,
}

impl Ax {
    /// (u, v, depth) for a model point; smaller depth is nearer the viewer.
    fn proj(self, p: V3) -> (f64, f64, f64) {
        match self {
            Ax::Front => (p[0], p[2], p[1]),
            Ax::Top => (p[0], p[1], -p[2]),
            Ax::Right => (p[1], p[2], -p[0]),
        }
    }
    fn view_dir(self) -> V3 {
        // Direction from the model towards the viewer.
        match self {
            Ax::Front => [0.0, -1.0, 0.0],
            Ax::Top => [0.0, 0.0, 1.0],
            Ax::Right => [1.0, 0.0, 0.0],
        }
    }
    fn name(self) -> &'static str {
        match self {
            Ax::Front => "FRONT",
            Ax::Top => "TOP",
            Ax::Right => "RIGHT",
        }
    }
}

struct Zbuf {
    w: usize,
    h: usize,
    u0: f64,
    v0: f64,
    k: f64,
    z: Vec<f64>,
}

impl Zbuf {
    fn new(meshes: &[&Mesh], ax: Ax, bb: (f64, f64, f64, f64)) -> Zbuf {
        let (u0, v0, u1, v1) = bb;
        let span = (u1 - u0).max(v1 - v0).max(1e-300);
        let k = 1400.0 / span;
        let w = ((u1 - u0) * k) as usize + 3;
        let h = ((v1 - v0) * k) as usize + 3;
        let mut zb = Zbuf { w, h, u0: u0 - 1.0 / k, v0: v0 - 1.0 / k, k, z: vec![f64::INFINITY; w * h] };
        for m in meshes {
            let p: Vec<(f64, f64, f64)> = m
                .pos
                .iter()
                .map(|q| {
                    let (u, v, d) = ax.proj(*q);
                    ((u - zb.u0) * k, (v - zb.v0) * k, d)
                })
                .collect();
            for t in &m.tri {
                let (a, b, c) = (p[t[0] as usize], p[t[1] as usize], p[t[2] as usize]);
                let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                if area == 0.0 {
                    continue;
                }
                let x0 = a.0.min(b.0).min(c.0).floor().max(0.0) as usize;
                let x1 = (a.0.max(b.0).max(c.0).ceil() as usize).min(w - 1);
                let y0 = a.1.min(b.1).min(c.1).floor().max(0.0) as usize;
                let y1 = (a.1.max(b.1).max(c.1).ceil() as usize).min(h - 1);
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                        let w0 = ((b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px)) / area;
                        let w1 = ((c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let z = w0 * a.2 + w1 * b.2 + w2 * c.2;
                        let i = y * w + x;
                        if z < zb.z[i] {
                            zb.z[i] = z;
                        }
                    }
                }
            }
        }
        zb
    }

    /// True when the point is not hidden behind other surfaces.
    fn visible(&self, u: f64, v: f64, d: f64, eps: f64) -> bool {
        let x = ((u - self.u0) * self.k) as i64;
        let y = ((v - self.v0) * self.k) as i64;
        let mut far = f64::NEG_INFINITY;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (xx, yy) = (x + dx, y + dy);
                if xx < 0 || yy < 0 || xx >= self.w as i64 || yy >= self.h as i64 {
                    far = f64::INFINITY;
                    continue;
                }
                far = far.max(self.z[yy as usize * self.w + xx as usize]);
            }
        }
        d <= far + eps
    }
}

/// Drawing edges of a mesh for one view: sharp edges, silhouettes, borders.
fn view_edges(m: &Mesh, ax: Ax) -> Vec<(V3, V3)> {
    let mut et: FxHashMap<(u32, u32), Vec<u32>> = map_cap(m.tri.len() * 2);
    for (i, t) in m.tri.iter().enumerate() {
        for k in 0..3 {
            et.entry(ekey(t[k], t[(k + 1) % 3])).or_default().push(i as u32);
        }
    }
    let n: Vec<V3> = m.tri.iter().map(|t| normalize(m.tri_normal(t))).collect();
    let vd = ax.view_dir();
    let mut keys: Vec<&(u32, u32)> = et.keys().collect();
    keys.sort_unstable();
    let mut out = Vec::new();
    for e in keys {
        let ts = &et[e];
        let keep = if ts.len() != 2 {
            true
        } else {
            let (a, b) = (n[ts[0] as usize], n[ts[1] as usize]);
            let sharp = dot(a, b) < 0.94;
            let (fa, fb) = (dot(a, vd), dot(b, vd));
            let sil = (fa > 1e-9) != (fb > 1e-9);
            sharp || sil
        };
        if keep {
            out.push((m.pos[e.0 as usize], m.pos[e.1 as usize]));
        }
    }
    out
}

struct Seg {
    a: (f64, f64),
    b: (f64, f64),
    hidden: bool,
}

fn view_segments(meshes: &[&Mesh], ax: Ax, bb: &Bbox) -> Vec<Seg> {
    let (mut u0, mut v0, mut u1, mut v1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for c in 0..8 {
        let p =
            [if c & 1 == 0 { bb.min[0] } else { bb.max[0] }, if c & 2 == 0 { bb.min[1] } else { bb.max[1] }, if c & 4 == 0 { bb.min[2] } else { bb.max[2] }];
        let (u, v, _) = ax.proj(p);
        u0 = u0.min(u);
        v0 = v0.min(v);
        u1 = u1.max(u);
        v1 = v1.max(v);
    }
    let zb = Zbuf::new(meshes, ax, (u0, v0, u1, v1));
    let px = 1.0 / zb.k;
    let eps = px * 3.0 + bb.diag() * 1e-6;
    let mut out = Vec::new();
    for m in meshes {
        for (p, q) in view_edges(m, ax) {
            let (pu, pv, pd) = ax.proj(p);
            let (qu, qv, qd) = ax.proj(q);
            let l = ((qu - pu).powi(2) + (qv - pv).powi(2)).sqrt();
            if l < px * 0.25 {
                continue; // edge seen end-on
            }
            let steps = ((l / px) as usize).clamp(2, 4000);
            let mut start = 0usize;
            let mut state: Option<bool> = None;
            let at = |i: usize| {
                let t = i as f64 / steps as f64;
                (pu + (qu - pu) * t, pv + (qv - pv) * t, pd + (qd - pd) * t)
            };
            for i in 0..=steps {
                let (u, v, d) = at(i);
                let vis = zb.visible(u, v, d, eps);
                match state {
                    None => state = Some(vis),
                    Some(s) if s != vis => {
                        let (a, b) = (at(start), at(i));
                        out.push(Seg { a: (a.0, a.1), b: (b.0, b.1), hidden: !s });
                        start = i;
                        state = Some(vis);
                    }
                    _ => {}
                }
            }
            if let Some(s) = state {
                let (a, b) = (at(start), at(steps));
                out.push(Seg { a: (a.0, a.1), b: (b.0, b.1), hidden: !s });
            }
        }
    }
    out
}

/// Circles (holes and bosses) seen face-on in a view: (u, v, diameter).
fn circles(meshes: &[&Mesh], ax: Ax) -> Vec<(f64, f64, f64)> {
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    let vd = ax.view_dir();
    for m in meshes {
        let Ok(ft) = crate::ops::features(m) else { continue };
        for f in 0..ft.faces.len() as u32 {
            if dot(ft.faces[f as usize].normal, vd).abs() < 0.999 {
                continue;
            }
            let Ok(loops) = crate::ops::face_loops(m, &ft, f) else { continue };
            for l in loops {
                if l.len() < 12 {
                    continue;
                }
                let pts: Vec<(f64, f64)> = l
                    .iter()
                    .map(|&i| {
                        let (u, v, _) = ax.proj(m.pos[i as usize]);
                        (u, v)
                    })
                    .collect();
                let n = pts.len() as f64;
                // Centre of the bounding box: exact for regular polygons and
                // unaffected by extra vertices on one side.
                let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
                for p in &pts {
                    lo = (lo.0.min(p.0), lo.1.min(p.1));
                    hi = (hi.0.max(p.0), hi.1.max(p.1));
                }
                let c = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
                let rs: Vec<f64> = pts.iter().map(|p| ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt()).collect();
                let r = rs.iter().sum::<f64>() / n;
                if r <= 0.0 || rs.iter().any(|x| (x - r).abs() > 0.01 * r) {
                    continue;
                }
                // Use the circumscribed radius (the polygon's vertices lie on the circle).
                let rmax = rs.iter().cloned().fold(0.0, f64::max);
                let d = 2.0 * rmax;
                let tol = 1e-6 * (1.0 + d);
                if !out.iter().any(|o| (o.0 - c.0).abs() < tol && (o.1 - c.1).abs() < tol && (o.2 - d).abs() < tol) {
                    out.push((c.0, c.1, d));
                }
            }
        }
    }
    out.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal).then(a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)));
    out.truncate(8);
    out
}

fn f(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    let r = if r == 0.0 { 0.0 } else { r };
    crate::json::num_str(r)
}

/// Round a dimension for display: up to 3 decimals, no trailing zeros.
fn dim(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    crate::json::num_str(if r == 0.0 { 0.0 } else { r })
}

/// Build the SVG drawing for a model.
pub fn svg(model: &Model, title: &str) -> String {
    let meshes: Vec<&Mesh> = model.parts.iter().map(|p| &p.mesh).filter(|m| !m.is_empty()).collect();
    let mut bb = Bbox::empty();
    for m in &meshes {
        bb = bb.union(&m.bbox());
    }
    let (pw, ph) = (297.0, 210.0);
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s += &format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}mm\" height=\"{}mm\" viewBox=\"0 0 {} {}\" font-family=\"Helvetica, Arial, sans-serif\">\n",
        pw, ph, pw, ph
    );
    s += "<rect x=\"0\" y=\"0\" width=\"297\" height=\"210\" fill=\"white\"/>\n";
    s += "<rect x=\"5\" y=\"5\" width=\"287\" height=\"200\" fill=\"none\" stroke=\"black\" stroke-width=\"0.5\"/>\n";
    if bb.is_empty() {
        s += "</svg>\n";
        return s;
    }
    let size = bb.size();
    let (sx, sy, sz) = (size[0].max(1e-9), size[1].max(1e-9), size[2].max(1e-9));
    // Layout: top view above front view, right view to the right.
    let gap = 28.0;
    let (aw, ah) = (pw - 30.0 - gap - 20.0, ph - 40.0 - gap - 20.0);
    let k = (aw / (sx + sy)).min(ah / (sz + sy));
    let left = 25.0 + (aw - k * (sx + sy)) / 2.0;
    let top = 22.0 + (ah - k * (sz + sy)) / 2.0;
    // Paper origins (lower-left of each view's box in model u/v).
    let front_o = (left, top + k * sy + gap + k * sz);
    let top_o = (left, top + k * sy);
    let right_o = (left + k * sx + gap, top + k * sy + gap + k * sz);
    let views = [(Ax::Front, front_o, (bb.min[0], bb.min[2])), (Ax::Top, top_o, (bb.min[0], bb.min[1])), (Ax::Right, right_o, (bb.min[1], bb.min[2]))];
    for (ax, o, umin) in views {
        let to_paper = |u: f64, v: f64| (o.0 + (u - umin.0) * k, o.1 - (v - umin.1) * k);
        let segs = view_segments(&meshes, ax, &bb);
        let (mut vis, mut hid) = (String::new(), String::new());
        for sg in &segs {
            let (a, b) = (to_paper(sg.a.0, sg.a.1), to_paper(sg.b.0, sg.b.1));
            let d = format!("M{} {}L{} {}", f(a.0), f(a.1), f(b.0), f(b.1));
            if sg.hidden {
                hid += &d;
            } else {
                vis += &d;
            }
        }
        if !hid.is_empty() {
            s += &format!("<path d=\"{}\" fill=\"none\" stroke=\"#777\" stroke-width=\"0.18\" stroke-dasharray=\"1.2 0.8\"/>\n", hid);
        }
        if !vis.is_empty() {
            s += &format!("<path d=\"{}\" fill=\"none\" stroke=\"black\" stroke-width=\"0.35\" stroke-linecap=\"round\"/>\n", vis);
        }
        let vmax = match ax {
            Ax::Front | Ax::Right => bb.max[2],
            Ax::Top => bb.max[1],
        };
        let (lx, ly) = to_paper(umin.0, vmax);
        s += &format!("<text x=\"{}\" y=\"{}\" font-size=\"3\" fill=\"#333\">{}</text>\n", f(lx), f(ly - 3.0), ax.name());
        // Diameter callouts.
        for (i, (cu, cv, d)) in circles(&meshes, ax).into_iter().enumerate() {
            let (px, py) = to_paper(cu, cv);
            let r = d / 2.0 * k;
            let ang: f64 = 0.785 + 0.35 * i as f64;
            let (ex, ey) = (px + r * m::cos(ang), py - r * m::sin(ang));
            let (tx, ty) = (ex + 6.0, ey - 6.0);
            s += &format!(
                "<path d=\"M{} {}L{} {}L{} {}\" fill=\"none\" stroke=\"#1a4f9c\" stroke-width=\"0.2\"/><text x=\"{}\" y=\"{}\" font-size=\"2.6\" fill=\"#1a4f9c\">\u{2300}{}</text>\n",
                f(ex), f(ey), f(tx), f(ty), f(tx + 8.0), f(ty), f(tx + 0.5), f(ty - 0.6), dim(d)
            );
        }
    }
    // Overall dimensions.
    let dim_h = |s: &mut String, x0: f64, x1: f64, y: f64, yref: f64, val: f64| {
        *s += &format!(
            "<path d=\"M{x0} {yr}L{x0} {y2}M{x1} {yr}L{x1} {y2}\" stroke=\"#1a4f9c\" stroke-width=\"0.15\"/><path d=\"M{x0} {y}L{x1} {y}\" stroke=\"#1a4f9c\" stroke-width=\"0.2\" marker-start=\"url(#a)\" marker-end=\"url(#a)\"/><text x=\"{xm}\" y=\"{yt}\" font-size=\"3\" text-anchor=\"middle\" fill=\"#1a4f9c\">{v}</text>\n",
            x0 = f(x0), x1 = f(x1), y = f(y), yr = f(yref), y2 = f(y + if y > yref { 1.5 } else { -1.5 }), xm = f((x0 + x1) / 2.0), yt = f(y - 1.0), v = dim(val)
        );
    };
    let dim_v = |s: &mut String, y0: f64, y1: f64, x: f64, xref: f64, val: f64| {
        let xm = f(x - 1.0);
        let ym = f((y0 + y1) / 2.0);
        *s += &format!(
            "<path d=\"M{xr} {y0}L{x2} {y0}M{xr} {y1}L{x2} {y1}\" stroke=\"#1a4f9c\" stroke-width=\"0.15\"/><path d=\"M{x} {y0}L{x} {y1}\" stroke=\"#1a4f9c\" stroke-width=\"0.2\" marker-start=\"url(#a)\" marker-end=\"url(#a)\"/><text x=\"{xm}\" y=\"{ym}\" font-size=\"3\" text-anchor=\"middle\" fill=\"#1a4f9c\" transform=\"rotate(-90 {xm} {ym})\">{v}</text>\n",
            xr = f(xref), x2 = f(x + if x > xref { 1.5 } else { -1.5 }), x = f(x), y0 = f(y0), y1 = f(y1), v = dim(val)
        );
    };
    s += "<defs><marker id=\"a\" viewBox=\"0 0 10 10\" refX=\"5\" refY=\"5\" markerWidth=\"4\" markerHeight=\"4\" orient=\"auto-start-reverse\"><path d=\"M0 0L10 5L0 10z\" fill=\"#1a4f9c\"/></marker></defs>\n";
    // Width under the front view, height left of the front view, depth left of the top view.
    dim_h(&mut s, front_o.0, front_o.0 + k * sx, front_o.1 + 8.0, front_o.1 + 1.0, size[0]);
    dim_v(&mut s, front_o.1, front_o.1 - k * sz, front_o.0 - 8.0, front_o.0 - 1.0, size[2]);
    dim_v(&mut s, top_o.1, top_o.1 - k * sy, top_o.0 - 8.0, top_o.0 - 1.0, size[1]);
    // Title block.
    let names: Vec<&str> = model.parts.iter().map(|p| p.name.as_str()).collect();
    let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    s += "<rect x=\"192\" y=\"185\" width=\"100\" height=\"20\" fill=\"none\" stroke=\"black\" stroke-width=\"0.35\"/>\n";
    s += &format!("<text x=\"195\" y=\"192\" font-size=\"4\">{}</text>\n", esc(title));
    s += &format!(
        "<text x=\"195\" y=\"198\" font-size=\"2.6\">parts: {}</text>\n<text x=\"195\" y=\"202.5\" font-size=\"2.6\">units: {}   scale: 1:{}   third-angle projection</text>\n",
        esc(&names.join(", ")),
        model.unit.name(),
        dim(model.unit.mm() / k)
    );
    s += "</svg>\n";
    s
}
