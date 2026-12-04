//! The compact language reference printed by `claykit spec`.

/// Short reference (kept under 600 tokens; a test checks the size).
pub const SPEC: &str = r##"claykit script (.clay): one statement per line, # comments, angles in degrees.
units mm|cm|m|in (first line, default mm); 5mm 2cm 1in 30deg
let w = 40 (value); part body = ... (output); fn peg(r, h=10) = cyl(r, h)
set seg = 64 / set res = 0.5 (circle facets / organic cell size)
assert body.volume > 1000, "msg"; print body.bbox
Math: + - * / % ^ == < >= and or not; if c then a else b; [1, 2]; v.x; l[0]
 [for i in 0..4 if i != 2: e]; sin cos sqrt abs min max round floor clamp
 count sum flat range norm dot cross random(seed, n)
Solids sit on z=0, centred in x/y (center=true centres z):
 box(x, y, z) cube(s) cyl(r, h) cone(r1, r2, h) sphere(r) torus(R, r) text("Hi", 10, h=1)
 extrude(p, h) revolve(p, angle) sweep(p, path) loft([p1, p2], z=[0, 9])
 profiles p: rect(w, h) circle(r) ngon(n, r) polygon([[x, y], ...]); p1 - p2
a + b union, a - b difference, a & b intersection; lists work: plate - holes
Methods return new shapes: chain or reassign (b = b.move(z=5)); a lone shape line is an error.
 .move(x, y, z) .rotate(x, y, z) .scale(s) .mirror("x") .color("red"|"#ff8800")
 .linear(n, x=10) .radial(n) .grid(nx, ny, dx, dy) .at([[x, y, z], ...])
 .fillet(r, edges="vertical") .chamfer(d, edges="top outer, z>5")
 edges: top bottom front back left right vertical horizontal outer inner convex concave all
 .shell(t, open="top") .repair()
Organic: ball(r) ellipsoid(rx, ry, rz) capsule(a, b, r) tube(points, r) blend([..], k)
Queries: s.volume .area .bbox .size .center .closed .genus .parts
 clearance(a, b) overlap(a, b) section(s, z=5).area|.loops
import("f.stl"|"f.obj"|"f.glb")
Output: claykit run m.clay -o x.stl|obj|glb|3mf|step|png|svg
"##;

#[cfg(test)]
mod tests {
    #[test]
    fn spec_is_short() {
        // A guard against growth: the spec must stay under 600 tokens, and
        // on this text cl100k and o200k give about 2.77 characters per token.
        // `bench/spec_tokens.py` counts exactly (598 and 596 at 1652 chars).
        assert!(super::SPEC.len() <= 1660, "spec is {} characters", super::SPEC.len());
    }
}
