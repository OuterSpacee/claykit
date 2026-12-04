# Working on claykit

Notes for anyone (person or coding agent) changing this repository. To *use*
claykit for modeling, read `SKILL.md` instead.

## Layout

- `crates/claykit` - the library. No I/O: scripts and bytes in, meshes,
  numbers, images and file bytes out.
  - `exact.rs`, `boolean.rs`, `cdt.rs`, `selfx.rs`, `cleanup.rs` - mesh
    booleans on an integer grid with exact predicates.
  - `sdf.rs` - signed distance fields, smooth blends, the tetrahedral mesher.
  - `ops.rs` - fillet/chamfer, shell, sweep, loft, decimate and
    error-bounded simplification, repair, clearance, section.
  - `text.rs`, `font_data.rs` - solid text from the embedded Hershey stroke
    font (its notice is in `NOTICE`).
  - `lang/` - parser, evaluator, builtins, lint, JSON graph, `spec`.
  - `render.rs`, `drawing.rs`, `io.rs` - PNG/APNG renderer, SVG drawings,
    import and export.
  - `api.rs` - the shared entry points used by the CLI, MCP server and WASM.
  - `mcp.rs` - the MCP protocol and tools (file access through a host trait),
    shared by `claykit mcp` and the npm package's `mcp` command.
- `crates/claykit-cli` - the `claykit` binary and the MCP stdio loop.
- `crates/claykit-wasm` - C-ABI WebAssembly exports; `npm/` wraps them for Node.
- `examples/` - every file must run cleanly; CI runs them all.
- `bench/` - scripts that produce every number in the README.

## Rules

- Every result that leaves the kernel must pass `Mesh::report().is_solid()`.
  Fail with a message that names the parts involved rather than return a
  broken mesh.
- Same input, same bytes: no clocks, no random seeds, no platform-dependent
  iteration order (use `util::FxHashMap`, which iterates in insertion
  order), and math through `math::m` (portable `libm`).
- No new dependencies without measuring the binary and WASM sizes
  (`python bench/bench.py`). No C dependencies.
- Language changes: update `lang/spec.rs` (it must stay under 600 tokens:
  `python bench/spec_tokens.py` counts them, a test caps its length), `lint.rs` if needed, and add a test in `crates/claykit/tests/lang.rs`.
- Code blocks marked `clay` in `README.md` and `SKILL.md` are run by the
  test suite; keep them working.

## Commands

```sh
cargo build --release
cargo test --release --workspace          # about 2 minutes
cargo clippy --release --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
FUZZ_N=60000 cargo test --release --test bool_fuzz -- --ignored   # 60 000 more random cases
python bench/bench.py                     # sizes and timings -> bench/RESULTS.md
python bench/vs_blender.py                # same models in headless Blender -> bench/VS_BLENDER.md (needs Blender)
```
