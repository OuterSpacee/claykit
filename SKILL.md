---
name: claykit
description: Model 3D parts and organic shapes from a short text script, check them (closed, volume, clearances, asserts), render PNG previews without a GPU and export STL, OBJ, GLB, 3MF, STEP or a dimensioned SVG drawing. Use when asked to design, modify, check or export a 3D-printable or CAD-like part, or a smooth organic shape.
---

# claykit

`claykit` turns a `.clay` script into closed, checked solids. Every result is
validated (closed, 2-manifold, consistently oriented, no NaN) before
anything is written; on any error nothing is written.

## Loop

1. `claykit spec` once: the whole language in under 600 tokens.
2. Write `part.clay`. Put the design intent in `assert` lines.
3. `claykit check part.clay --json`: parts with volume, size, triangle
   count, closed/genus, assert results; or an error with line, column,
   cause, hint and the names of the parts involved.
4. `claykit render part.clay -o part.png --view 4` and look at the image
   (`--view iso|front|back|left|right|top|bottom|4`).
5. `claykit run part.clay -o part.stl -o part.3mf -o part.step` to export.

`claykit lint part.clay` prints nothing when the script is clean. It also
evaluates the script and reports parts that overlap (with the volume), sit
inside another part, or are duplicates; fix those before exporting.
With the MCP server (`claykit mcp`) the same steps are the tools `spec`,
`run`, `render`, `lint` and `inspect`.

## Script basics

```clay
# Mounting plate: units first, then values, then parts.
units mm
set seg = 64

let w = 80
# Patterns start at the shape's position: move the first copy, then repeat.
let holes = cyl(2.6, 20).move(-(w - 16) / 2, -17, -5).grid(2, 2, w - 16, 34)

part plate = (box(w, 50, 5) - holes)
    .fillet(4, edges="vertical")
    .chamfer(0.6, edges="top")
    .color("steelblue")

assert plate.closed
assert plate.genus == 4, "four through holes"
assert plate.volume > 15000, "plate too light"
print "mass in PLA:", round(plate.volume * 1.24e-3), "g"
```

- Solids sit on z = 0 and are centred in x and y; `center=true` centres z.
- `a + b` union, `a - b` difference, `a & b` intersection. Lists work as
  operands: `plate - holes` cuts every hole in one batched boolean, which is
  much faster than one statement per hole.
- Selectors for `.fillet` / `.chamfer`: `top bottom front back left right
  vertical horizontal outer inner convex concave all`, coordinate tests such
  as `z>60`, combined with spaces (and) or commas (or). Convex edges are cut
  away; concave edges (inside corners, the foot of a boss) are filled.
  Where three rounded edges meet at a right-angled corner the corner becomes
  a sphere patch. An edge that cannot be rounded gives an error that names
  it (from and to coordinates); add `convex` or a coordinate test to the
  selector to leave it out.
- `text("LABEL", 6, h=1)` is a solid (stroke font, capitals 6 tall, 1
  thick, centred like the other solids): subtract it to engrave, add it to
  emboss.
- `part name = ...` is an output; `let` values are not exported.
- Methods return a new shape; they never change a part in place. Write
  `plate = plate.move(z=5)` or chain the method in the definition.
  `plate.move(z=5)` alone on a line is an error (and a lint finding).

## Organic shapes

```clay
units mm
set res = 1.5

let arm = capsule([0, 0, 20], [35, 0, 45], 7)
part mascot = blend([ball(20).move(z=20), arm, arm.mirror("x"), ellipsoid(14, 12, 18).move(z=52)], k=6)
    .color("clay")

assert mascot.closed
assert mascot.parts == 1
```

`blend(list, k)` fuses smooth shapes with a blend radius `k`; `res` is the
mesh cell size (smaller is finer and slower). Organic shapes become ordinary
solids when combined with `+ - &` or exported. Their meshes are simplified
within a tenth of `res` (still closed); `set simplify = false` keeps every
triangle.

## Checks worth asserting

- `x.closed`, `x.parts == 1`, `x.genus == n` (number of through holes).
- `clearance(a, b) > 0.2` (gap between two parts), `overlap(a, b) == 0`.
- `section(x, z=10).loops`, `.area`, `.perimeter`.
- `x.size.z <= 40`, `x.bbox`, `x.center`, `x.volume`, `x.area`.

A failed assert prints both sides of the comparison and the line.

## Gotchas

- Units apply to the whole file (`units mm|cm|m|in`); suffixes like `5mm`
  or `30deg` are accepted on numbers.
- Angles are in degrees everywhere.
- Fillet and chamfer sizes must fit inside the faces they touch (half the
  width of a face whose far edge is rounded too); a size that does not fit,
  or one too small to change the part, is an error that names the edge and
  gives the largest size that fits.
- `.offset(-d)` deeper than the shape is an error that gives roughly the
  deepest offset that leaves something.
- `loft` keeps every corner of every profile; profiles with the same number
  of corners are joined corner to corner. Profiles with holes (`p1 - p2`)
  need the same number of holes; the n-th holes are lofted together and cut
  out.
- `import("file.stl")` reads files relative to the script; `--sandbox`
  forbids it.
