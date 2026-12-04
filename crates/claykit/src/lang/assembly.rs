//! Checks between output parts: interpenetration, containment and
//! duplicates. Parts that only touch (shared faces, edges or points) are fine.

use super::Part;
use crate::boolean::{boolean, grid_quantum, BoolOp};
use crate::util::fmt_num;

/// One finding: the line of the part it is reported on, and the message.
pub type Finding = (u32, String);

/// Compare every pair of parts whose bounding boxes overlap. `lines` gives
/// the line where each part is defined (0 if unknown).
pub fn check(parts: &[Part], lines: &[u32], unit: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let boxes: Vec<_> = parts.iter().map(|p| p.mesh.bbox()).collect();
    let vols: Vec<f64> = parts.iter().map(|p| p.mesh.volume()).collect();
    for j in 0..parts.len() {
        for i in 0..j {
            let (a, b) = (&boxes[i], &boxes[j]);
            if a.is_empty() || b.is_empty() || (0..3).any(|k| a.max[k] <= b.min[k] || b.max[k] <= a.min[k]) {
                continue;
            }
            let (pa, pb) = (&parts[i], &parts[j]);
            let Ok(both) = boolean(&pa.mesh, &pb.mesh, BoolOp::Intersection) else { continue };
            let vi = both.volume().max(0.0);
            // Snapping to the boolean grid can leave slivers of about one
            // grid step over the contact area of parts that only touch.
            let q = grid_quantum(&[&pa.mesh, &pb.mesh]);
            let tol = (q * pa.mesh.area().min(pb.mesh.area())).max(1e-9 * vols[i].min(vols[j]));
            if vi <= tol {
                continue;
            }
            let line = lines.get(j).copied().unwrap_or(0);
            let (na, nb) = (&pa.name, &pb.name);
            let same_a = (vi - vols[i]).abs() <= tol;
            let same_b = (vi - vols[j]).abs() <= tol;
            let msg = if same_a && same_b {
                format!("parts `{}` and `{}` are the same solid (one is a duplicate); remove one of them", na, nb)
            } else if same_a {
                format!("part `{}` is entirely inside part `{}`", na, nb)
            } else if same_b {
                format!("part `{}` is entirely inside part `{}`", nb, na)
            } else {
                format!("parts `{}` and `{}` overlap by {} {}^3; subtract one from the other, move them apart, or join them with +", na, nb, fmt_num(vi), unit)
            };
            out.push((line, msg));
        }
    }
    out
}
