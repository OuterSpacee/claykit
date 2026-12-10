<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/wordmark-on-dark.svg">
    <img src="docs/brand/wordmark-on-light.svg" alt="claykit" height="52">
  </picture>
</h1>

<p align="center"><b>Headless 3D modeling for scripts and agents</b></p>

<p align="center">
  <a href="https://www.npmjs.com/package/claykit"><img src="https://img.shields.io/npm/v/claykit?label=npm&color=E0764E" alt="npm version"></a>
  <a href="https://crates.io/crates/claykit-cli"><img src="https://img.shields.io/crates/v/claykit-cli?label=crates.io&color=E0764E" alt="crates.io version"></a>
  <a href="https://github.com/OuterSpacee/claykit/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/OuterSpacee/claykit/ci.yml?branch=main&label=CI" alt="CI status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-Apache--2.0-8b949e" alt="Licence: Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://synvor.com/open-source/claykit">Documentation</a> ·
  <a href="#install">Install</a> ·
  <a href="#use-from-an-agent">Use from an agent</a> ·
  <a href="#examples">Examples</a> ·
  <a href="#numbers">Numbers</a>
</p>

Write a short text script, get closed, checked solids, a preview image and
standard files. One small pure-Rust binary, also built as WebAssembly
(`npx claykit`) and as an MCP server.

<p align="center">
  <img src="docs/images/bracket.png" width="31%" alt="Wall bracket with fillets, chamfers and holes">
  <img src="docs/images/knot.png" width="31%" alt="Trefoil knot blended from 100 ellipsoids">
  <img src="docs/images/lamp.png" width="31%" alt="Lamp shade with 280 holes">
</p>

| Measured on one machine ([bench/RESULTS.md](bench/RESULTS.md)) | |
|---|---:|
| native binary (Windows, release) | 1,086,976 bytes |
| WebAssembly module | 929,326 bytes (356,277 gzipped) |
| language reference (`claykit spec`) | 598 tokens (cl100k), 596 (o200k) |
| lamp shade: hollow sphere minus 280 holes | 2.7 s, 91 450 triangles |
| lattice mast: 148 beams joined one statement at a time | 1.1 s |
| 100 seeded boards, 24 blind holes each, one statement per hole | 23.9 s in total |
| trefoil knot: 100 ellipsoids blended into one skin | 4.8 s, 32 330 triangles |
| boolean fuzz: 60,000 random cases, all valid | 198 s |
| bracket with 6 holes, start to STL file | 68 ms; headless Blender 5.2: 2.6 s ([comparison](#compared-with-headless-blender)) |

Reproduce with `python bench/bench.py --runs 3 --long` (Intel i9-10900K,
Windows 11; whole-process wall-clock times, single-threaded).

```clay
units mm
set seg = 64

let holes = cyl(3.2, 20).move(z=-5).at([[-18, 10, 0], [18, 10, 0]])
part bracket = (box(60, 50, 6) + box(60, 6, 40).move(y=-22) - holes)
    .fillet(2.5, edges="vertical")
    .color("steelblue")

assert bracket.closed
assert bracket.genus == 2
assert clearance(bracket, box(10, 10, 10).move(0, 60, 0)) > 20
print "mass in aluminium:", round(bracket.volume * 2.7e-3), "g"
```

```console
$ claykit run bracket.clay -o bracket.3mf -o bracket.png
mass in aluminium: 80 g
part bracket: volume 29634.9 mm^3, size 60 x 50 x 40 mm, 1796 triangles, closed (genus 2, 1 piece)
asserts: 3 passed
wrote bracket.3mf (21800 bytes)
wrote bracket.png (13092 bytes)
```

## What it does

- **Solid modeling with exact booleans.** Union, difference and
  intersection run on an integer grid with exact predicates, so nearly
  coincident faces, shared edges and slivers do not break them. Every
  result is checked: closed, 2-manifold, consistently oriented, no NaN.
- **Organic shapes.** Balls, ellipsoids, capsules and tubes blend into one
  smooth skin (signed distance fields meshed into a closed manifold, then
  simplified within a tenth of the cell size).
- **Modeling operations.** Fillet and chamfer with edge selectors (`top`,
  `vertical`, `outer`, `concave`, `z>60`, ...) on outside and inside edges,
  with sphere-patch corners where three rounded edges meet; shell, sweep,
  loft, extrude, revolve, patterns, 3D text for embossing and engraving,
  mesh import, repair and decimation.
- **Checks in the script.** `assert` with comparisons and messages; queries
  for volume, area, bounding box, genus, clearance between parts and
  cross-sections. A failed assert prints both values and the line.
- **Assembly checks.** `check`, `run` and `lint` warn when two output parts
  interpenetrate (with the overlap volume), when one part sits inside
  another, and when two parts are duplicates. Parts that only touch are fine.
- **Errors an agent can act on.** Line, column, cause, a hint, and the
  names of the parts involved. Evaluation is transactional: on any error
  nothing is written.
- **Previews without a GPU.** A software renderer for single views, a 2x2
  sheet and turntables (numbered PNG frames plus an animated PNG), and a
  dimensioned SVG drawing (front, top and right views).
- **Standard files.** STL, OBJ, GLB, 3MF and STEP export; STL, OBJ and
  GLB import. STEP files hold one planar face per flat region, with holes
  as inner loops, and read back as valid solids in OpenCASCADE.
- **Deterministic.** The same input gives byte-identical output. No
  clocks, random seeds or platform-dependent math or iteration order; the
  native binary and the WebAssembly build write the same bytes.
- **For agents.** `claykit spec` prints the whole language in under 600
  tokens, `lint` is silent when a script is clean, every command takes
  `--json`, and `claykit mcp` (or `npx claykit mcp`) is an MCP server with
  five tools.

## Install

```sh
npm install -g claykit        # WebAssembly build, Node 20 or newer; or run it once with `npx claykit ...`
```

The native binary comes from crates.io and is built on your machine (needs Rust):

```sh
cargo install claykit-cli     # binary `claykit`
```

The library is the crate `claykit`.

## Commands

| Command | What it does |
|---|---|
| `claykit run model.clay -o out.stl -o out.png` | evaluate and write files: `.stl .obj .glb .3mf .step .png .svg` |
| `claykit check model.clay` | evaluate; report parts, volumes, sizes, closed/genus and asserts |
| `claykit lint model.clay` | static checks, then evaluation errors and assembly problems (parts that overlap, sit inside another part, or are duplicates); prints nothing when clean |
| `claykit render model.clay -o view.png --view 4` | preview: `iso front back left right top bottom`, or `4` for a 2x2 sheet |
| `claykit turntable model.clay -o frames/` | numbered PNG frames plus an animated PNG |
| `claykit drawing model.clay -o part.svg` | dimensioned front/top/right drawing |
| `claykit convert scan.stl -o scan.3mf --repair` | convert or repair a mesh |
| `claykit info scan.stl` | closed/manifold check, volume and size of a mesh file |
| `claykit to-json model.clay` | the model as a JSON operation graph (`run` accepts it too) |
| `claykit spec` | the language reference |
| `claykit mcp` | MCP server on stdin/stdout |

Options: `--json`, `--part NAME`, `--sandbox` (no file access from
scripts), `--size WxH`, `--no-edges`, `--frames N`, `--elevation DEG`,
`--delay MS`. Use `-` to read the model from stdin.

## Use from an agent

MCP, in the configuration file of any MCP client:

```json
{
  "mcpServers": {
    "claykit": { "command": "claykit", "args": ["mcp"] }
  }
}
```

Without the native binary, the npm package runs the same server on the
WebAssembly build: `"command": "npx", "args": ["claykit", "mcp"]`. Both give
the same answers and write the same bytes (`bench/mcp_session.py` drives
both with the official MCP Python client and compares them).

The tools are `spec`, `run` (evaluate, optionally write files), `render`
(returns a PNG), `lint` and `inspect` (check a mesh file). Without MCP, the
CLI with `--json` does the same. `SKILL.md` is a ready-made skill file that
teaches the loop: read the spec, write a script with asserts, check, look at
a render, export.

From JavaScript (Node 20 or newer), through the WebAssembly build:

```js
const ck = require('claykit');
const info = ck.evaluate('part plate = box(40, 30, 5) - cyl(4, 20).move(z=-5)');
console.log(info.parts[0].volume, info.parts[0].closed);
require('fs').writeFileSync('plate.3mf', ck.output('3mf'));
```

## The language

A file is a list of statements: `units`, `set`, `let`, `fn`, `part`,
`assert` and `print`. Parts are the outputs; everything else is a value.
Methods return new shapes, so a part is changed by reassigning it
(`pipe = pipe.move(z=5)`); a shape alone on a line is an error with a hint,
never a silent extra part.

```clay
units mm
set seg = 48

# A flanged tube: sweep, then a bolt circle with a pattern.
let path = [[0, 0, 0], [0, 0, 40], [30, 0, 70]]
let body = sweep(circle(10), path) - sweep(circle(8), [[0, 0, -1], [0, 0, 40], [31, 0, 71]])
let flange = (cyl(22, 5) - cyl(8, 20).move(z=-5) - cyl(2.2, 20).move(16, 0, -5).radial(6))

part pipe = (body + flange).color("silver")
assert pipe.closed
assert pipe.genus == 7, "bore plus six bolt holes"
```

The full reference is `claykit spec` (also in
[`crates/claykit/src/lang/spec.rs`](crates/claykit/src/lang/spec.rs)).

## Examples

Every example runs in CI; the images are made by `python examples/render.py`.

| | | |
|---|---|---|
| ![bracket](docs/images/bracket.png) [bracket](examples/bracket.clay): plate, wall and gusset with holes, fillets, chamfers | ![disc](docs/images/disc.png) [disc](examples/disc.clay): bevelled disc with a hole, built in both orders | ![pipe](docs/images/pipe.png) [pipe](examples/pipe.clay): swept bent tube with flanges |
| ![vase](docs/images/vase.png) [vase](examples/vase.clay): loft through four outlines, shelled with an open top | ![board](docs/images/board.png) [board](examples/board.clay): panel with 24 seeded blind holes | ![lamp](docs/images/lamp.png) [lamp](examples/lamp.clay): hollow sphere with 280 Fibonacci holes |
| ![mast](docs/images/mast.png) [mast](examples/mast.clay): lattice mast of 148 beams | ![knot](docs/images/knot.png) [knot](examples/knot.clay): trefoil knot, 100 ellipsoids blended into one skin | ![blob_tube](docs/images/blob_tube.png) [blob_tube](examples/blob_tube.clay): sphere fused with a thin tube |
| ![rounds](docs/images/rounds.png) [rounds](examples/rounds.clay): intersections of faceted rounds of equal radius | ![mount](docs/images/mount.png) [mount](examples/mount.clay): inside-corner fillets, sphere-patch corners, engraved text | ![four views](docs/images/bracket-4view.png) `render --view 4` |
| ![turntable](docs/images/vase-turntable.png) `turntable` (animated PNG) | | |

The dimensioned drawing of the bracket: [docs/images/bracket-drawing.svg](docs/images/bracket-drawing.svg).

## Numbers

Measured with `python bench/bench.py --runs 3 --long` on one machine
(Intel i9-10900K, Windows 11, rustc 1.99); full table in
[bench/RESULTS.md](bench/RESULTS.md). Times are wall-clock for the whole
process, single-threaded, median of three runs (the long cases run once),
while other builds were running on the same machine.

| | |
|---|---:|
| native binary, release (`claykit.exe`) | 1,086,976 bytes |
| WebAssembly module | 929,326 bytes (356,277 gzipped) |
| `claykit spec` | 1,652 characters, 598 tokens (cl100k), 596 (o200k) |

| Task | Time |
|---|---:|
| bracket: booleans, fillet, chamfer, asserts | 254 ms |
| mount: inside-corner fillets, sphere-patch corners, engraved text | 674 ms |
| lamp shade: hollow sphere minus 280 holes in one batched difference | 2.7 s |
| lamp shade: the same 280 holes cut one statement at a time | 2.7 s |
| lamp shade: 280 cuts with an `assert` after each (one boolean per cut, one run) | 54 s |
| lattice mast: 148 beams joined one statement at a time | 1.1 s |
| board: 24 blind holes, one statement and one `assert` per hole | 254 ms |
| 100 seeded boards like the one above (total of 100 runs) | 23.9 s |
| trefoil knot: 100 ellipsoids blended and simplified (32 330 triangles) | 4.8 s |
| sphere fused with a thin tube (28 510 triangles) | 1.2 s |
| vase: loft, shell with a 2 mm wall (12 382 triangles) | 4.2 s |
| render the bracket to an 800x600 PNG (including evaluation) | 622 ms |
| turntable: 24 frames 480x360 plus the animated PNG | 2.0 s |
| pipe: write STL, OBJ, GLB, 3MF and STEP | 229 ms |
| boolean fuzz: 60,000 random cases (one run) | 198 s |

Cutting 280 holes one statement at a time used to take 54 s against 2.7 s
batched: every boolean rebuilt the whole 90 000-triangle shade. Consecutive
cuts of the same solid are now batched automatically, with the same exact
boolean and the same validation; a statement in between that reads the
solid still forces one boolean per cut (the 54 s row).

The native binary and the WebAssembly build write byte-identical files
(all seven formats, every example) for the same script:
`python bench/same_bytes.py` checks this.

## Compared with headless Blender

The same five models, built by claykit and by Blender 5.2.2 LTS run headless
(`blender -b --factory-startup --python ...`), on the same machine. Each tool
starts as a new process, builds the model from the same primitives, facet
counts and positions, and writes a binary STL. Times are wall-clock for the
whole process (median of 5 runs after a warm-up run); memory is the peak
working set. Blender is shown with its two boolean solvers that gave a
closed solid. Full table, including Blender's Float solver:
[bench/VS_BLENDER.md](bench/VS_BLENDER.md); reproduce with
`python bench/vs_blender.py`.

| Model | claykit | Blender, Manifold solver | Blender, Exact solver |
|---|---:|---:|---:|
| a 20 mm cube (start-up cost) | 8 ms, 5 MiB | 2.5 s, 197 MiB | |
| L bracket: plate + wall, 6 holes | 68 ms, 8 MiB | 2.6 s, 203 MiB | 2.9 s, 281 MiB |
| panel, 24 blind holes flush with 4 faces | 86 ms, 7 MiB | 2.2 s, 205 MiB | 2.8 s, 256 MiB |
| lattice mast, 148 beams joined | 0.74 s, 11 MiB | 2.4 s, 232 MiB | 7.3 s, 404 MiB |
| lamp shade, hollow sphere minus 280 holes | 3.3 s, 87 MiB | 2.9 s, 372 MiB | 16.1 s, 1,968 MiB |
| size on disk | 1,086,976 bytes, 1 file | 943,587,045 bytes, 6,525 files | |

What the numbers say:

- **Blender needs 2.1 to 2.6 s to start and quit** before any modeling
  happens (the cube row: 2.5 s, of which 3 ms are spent in the script). For the small
  parts an agent makes most often, that is the whole difference: claykit is
  done in under 100 ms.
- **On the largest model Blender's Manifold solver is faster**: 2.9 s
  against 3.3 s for the lamp shade, with 0.9 s of that inside the script.
  claykit's boolean is single-threaded and exact; it is slower per triangle
  than Manifold and about five times faster than Blender's Exact solver here.
- **Both tools give the same solid.** All claykit results and all Blender
  results from the Manifold and Exact solvers are closed, and their volumes
  agree to within 0.001 % (the STL files are read back with
  `claykit info`). Blender's Float solver gave an open mesh with the
  wrong volume on all four boolean models, so it is left out above.
- **claykit writes more triangles** for the same shape: 92,780 against
  66,034 for the lamp shade, 3,128 against about 1,590 for the bracket. Flat
  regions cut by booleans are not re-merged into larger triangles yet.
- This compares one job, building solids from a script without a display.
  Blender does far more than that (rendering, sculpting, animation,
  subdivision surfaces); claykit does not try to.

## How it works

- **Booleans.** Input coordinates are snapped to an integer grid (24 bits
  per axis over the bounding box, so every grid point is exactly
  representable as a 32-bit float in exported files). Triangle-triangle
  intersections are computed as exact homogeneous points; each intersected
  triangle is re-triangulated with a constrained Delaunay triangulation;
  pieces are classified inside/outside with exact orientation tests and
  assembled into a mesh that is welded, cleaned and validated.
- **Organic shapes.** Blends are signed distance fields with a smooth
  minimum. The mesher samples a grid, splits each cell into six tetrahedra
  (always closed and manifold by construction), then relaxes the vertices
  along the surface for even triangles.
- **Fillets and chamfers** are built as solids along the selected edges
  (whole face loops become rings): cutters subtracted at outside edges,
  fillers added at inside edges, and a cube-minus-ball patch at each
  right-angled corner where three rounded edges meet, all with the exact
  boolean. Before building anything, each edge is checked against the faces
  next to it (measured across each face to its far edge, shared with the
  rounding there if that edge is selected too); a size that does not fit is
  an error that names the edge and gives the largest size that fits, and a
  rounding that would leave nothing or change nothing is an error too.
- **Loft** joins the profiles through every corner of every profile:
  where profiles differ, each gains points on its edges where the others
  have corners, matched corner to corner when the counts agree and by arc
  length with the least twist otherwise. A profile lofted to a copy of
  itself is an exact prism. Holes are lofted the same way and cut out.
- **Consecutive cuts** of the same solid (`x = x - a` on several lines in a
  row) are applied as one batched difference, so writing one statement per
  hole costs about the same as one statement with a list of holes.
- **Organic meshes** are simplified after meshing by quadric edge collapses
  that stop when an original face plane would move more than a tenth of the
  cell size; the result is checked for self-intersection and stays closed.
  `set simplify = false` keeps the full mesh.
- **STEP** export merges triangles that lie within one boolean grid step of
  a common plane into one face with an outer loop and inner loops, and
  declares that tolerance in the file. Curved surfaces stay faceted (see
  below).
- **Text** uses the Hershey Roman Simplex stroke font (embedded; terms in
  [NOTICE](NOTICE)): each stroke becomes a round-ended bar, and the bars are
  joined with the exact boolean.
- **The renderer** is a supersampled z-buffer rasterizer with three lights
  and screen-space outlines; PNG and APNG are written with a pure-Rust
  deflate.

## Tests

`cargo test --release --workspace` runs the kernel, language, CLI and
documentation tests, including:

- the seven acceptance scenarios this project was built against, each at
  kernel level and as a script (hollow sphere with two near-tangent cuts and
  a 280-hole lamp shade; 148-beam lattice mast with equal volume per tier;
  200 seeded boards with 24 blind holes on one and four faces; intersections
  of equal-radius faceted rounds; a bevelled disc in either order; a trefoil
  knot from 100 ellipsoids and a sphere-tube blend at six resolutions; asserts,
  turntables and failures that name the parts);
- 3 000 random boolean cases (60 000 more with
  `FUZZ_N=60000 cargo test --release --test bool_fuzz -- --ignored`),
  checking validity and volume identities;
- property tests for fillet, chamfer (including inside edges, pockets and
  sphere-patch corners checked against closed-form volumes), shell, sweep,
  loft, decimate, repair, the SDF mesher and its simplification;
- assembly warnings, the bare-method error, batched cuts, text and the
  STEP face structure;
- every `clay` code block in this README and in `SKILL.md`.

Exported files are also checked with independent tools:

- `python bench/verify_exports.py out/*.stl out/*.glb ...` loads STL, OBJ,
  GLB and 3MF with `trimesh` (watertight, consistent winding, volume);
- `python bench/verify_step.py --all` reads every example's STEP file with
  OpenCASCADE (`pip install cadquery-ocp`): it must transfer to one solid
  per part, pass `BRepCheck_Analyzer`, have closed shells, contain only
  planar faces, and its volume must match claykit's within one grid step
  times the surface area;
- `python bench/mcp_session.py` drives the native and the npm MCP servers
  with the official MCP Python client (`pip install mcp`) and checks that
  they return the same text and write the same bytes.

## What it does not do yet

- **No exact curved surfaces.** Everything is a triangle mesh. Cylinders
  and spheres are faceted (`set seg = ...`). STEP export merges flat regions
  into single planar faces, but curved walls are written as many planar
  facets, not as analytic cylinders, cones, spheres or tori: the mesh kernel
  does not carry a face's primitive through booleans and fillets, and the
  straight edges of a faceted wall would not lie on a true analytic surface,
  so writing one would give an invalid B-rep.
- **Fillet and chamfer limits.** Faces next to a rounded edge must be flat
  (a curved neighbour works only as a full loop, like the rim of a
  cylinder). Only right-angled corners where three rounded edges meet get a
  sphere patch; other corners keep the shape where the edge rounds meet,
  and a rounded loop follows sharp corners of its outline with a mitre. An
  edge whose neighbouring faces are narrower than the rounding is an error
  that names the edge, not a silent sharp edge or an empty part.
- **Text uses one stroke font** (Hershey Roman Simplex, printable ASCII
  only): letters are round-ended strokes, not outline fonts.
- **No subdivision surfaces and no 2D sketch constraints.**
- **Organic meshes are still large.** After simplification the
  100-ellipsoid knot has 32 330 triangles (159 192 with
  `set simplify = false`); `res` sets the detail, and `.decimate(ratio)`
  reduces further without an error bound.
- **One boolean per statement when cuts are interleaved.** Consecutive cuts
  of one solid are batched, but a statement in between that reads the solid
  (an `assert` after every hole, say) forces one boolean per cut: 280 holes
  cut that way take tens of seconds (see Numbers).
- **No GUI and no interactive viewer.** Previews are PNG files.
- **No prebuilt native binaries.** The npm package runs without a compiler; `cargo install` builds the native binary from source.

## Licence

Apache-2.0. See [LICENSE](LICENSE). Copies you pass on, changed or not, keep the [NOTICE](NOTICE) file,
which names the author and holds the short notice of the embedded Hershey stroke font used by `text()`.
