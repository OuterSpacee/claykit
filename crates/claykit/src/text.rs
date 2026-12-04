//! Solid text from the Hershey Roman Simplex stroke font (see NOTICE).
//!
//! Each glyph is a set of polylines in a grid where capital letters are 21
//! units tall. Every stroke segment is thickened into a flat-ended capsule
//! outline, extruded, and all pieces are joined with the exact boolean.

use crate::boolean::union_all;
use crate::math::m;
use crate::mesh::Mesh;
use crate::poly2d::{self, P2};

#[path = "font_data.rs"]
mod font_data;

/// Height of a capital letter in font units.
const CAP: f64 = 21.0;

/// Stroke polylines of a string in font units (y up, baseline at 0), and
/// the advance width of each line.
fn strokes(s: &str) -> Result<Vec<Vec<P2>>, String> {
    let mut out = Vec::new();
    let mut y0 = 0.0;
    for line in s.split('\n') {
        let mut x = 0.0;
        for ch in line.chars() {
            let c = ch as u32;
            if !(32..=126).contains(&c) {
                return Err(format!("character {:?} is not in the font (printable ASCII only)", ch));
            }
            let g = font_data::GLYPHS[(c - 32) as usize].as_bytes();
            let left = g[0] as f64 - b'R' as f64;
            let right = g[1] as f64 - b'R' as f64;
            let mut cur: Vec<P2> = Vec::new();
            for pair in g[2..].chunks(2) {
                if pair == b" R" {
                    if cur.len() > 1 {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                    continue;
                }
                let px = pair[0] as f64 - b'R' as f64;
                let py = pair[1] as f64 - b'R' as f64;
                cur.push([x + px - left, y0 + 9.0 - py]);
            }
            if cur.len() > 1 {
                out.push(cur);
            }
            x += right - left;
        }
        y0 -= CAP * 1.5;
    }
    Ok(out)
}

/// Outline of a segment thickened to width `w` with round ends.
fn capsule(a: P2, b: P2, w: f64, seg: usize) -> Vec<P2> {
    let r = w / 2.0;
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = m::hypot(dx, dy);
    let ang = if l > 0.0 { m::atan2(dy, dx) } else { 0.0 };
    let mut pts = Vec::with_capacity(2 * seg + 2);
    for (c, start) in [(b, ang - std::f64::consts::FRAC_PI_2), (a, ang + std::f64::consts::FRAC_PI_2)] {
        for i in 0..=seg {
            let t = start + std::f64::consts::PI * i as f64 / seg as f64;
            pts.push([c[0] + r * m::cos(t), c[1] + r * m::sin(t)]);
        }
    }
    pts
}

fn prism(poly: &[P2], h: f64) -> Result<Mesh, String> {
    let n = poly.len();
    let mut mesh = Mesh::new();
    for z in [0.0, h] {
        for q in poly {
            mesh.pos.push([q[0], q[1], z]);
        }
    }
    for t in poly2d::triangulate(poly)? {
        mesh.tri.push([t[0], t[2], t[1]]);
        mesh.tri.push([n as u32 + t[0], n as u32 + t[1], n as u32 + t[2]]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b, c, d) = (i as u32, j as u32, (n + j) as u32, (n + i) as u32);
        mesh.tri.push([a, b, c]);
        mesh.tri.push([a, c, d]);
    }
    Ok(mesh)
}

/// Text as a solid: capital letters `size` tall, `depth` thick (from z = 0
/// up), strokes `width` wide, round stroke ends with `seg` segments per
/// half circle. Lines are separated by "\n". The text starts at x = 0 with
/// its baseline at y = 0.
pub fn text(s: &str, size: f64, depth: f64, width: f64, seg: usize) -> Result<Mesh, String> {
    if !(size > 0.0 && depth > 0.0 && width > 0.0) {
        return Err("size, depth and stroke width must be greater than 0".into());
    }
    let k = size / CAP;
    let mut pieces = Vec::new();
    for line in strokes(s)? {
        for w in line.windows(2) {
            let (a, b) = ([w[0][0] * k, w[0][1] * k], [w[1][0] * k, w[1][1] * k]);
            pieces.push(prism(&capsule(a, b, width, seg.max(2)), depth)?);
        }
    }
    if pieces.is_empty() {
        return Err("the text has no visible characters".into());
    }
    union_all(pieces).map_err(|e| format!("could not join the letter strokes: {}", e.msg))
}
