# Contributing

Thanks for helping. Bug reports with a small `.clay` script that shows the
problem are the most useful thing you can send: the script, the command, and
what you expected.

## Before you open a pull request

```sh
cargo build --release
cargo test --release --workspace
cargo clippy --release --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

All three must pass on Linux, macOS and Windows (CI checks this). If you
change the WebAssembly interface or the npm wrapper:

```sh
cd npm && node build.js && node test.js
```

## What we look for

- **Valid solids only.** Every operation either returns a closed,
  consistently oriented 2-manifold or fails with a clear message that names
  the parts involved. Add a test for every bug you fix, at the level where
  it showed up (kernel test in `crates/claykit/tests/`, script test in
  `tests/lang.rs` or `tests/acceptance_script.rs`, CLI test in
  `crates/claykit-cli/tests/cli.rs`).
- **Determinism.** The same input must give byte-identical output on every
  platform. Use `util::FxHashMap`/`FxHashSet` and the `math::m` functions.
- **Small and pure Rust.** No C dependencies; new crates need a measured
  reason (`python bench/bench.py` reports the binary and WASM sizes).
- **Honest docs.** Every number in the README comes from `bench/`. Every
  `clay` code block in `README.md` and `SKILL.md` is run by the tests.
- **Short language reference.** `claykit spec` must stay under 600 tokens.

## Layout

See `AGENTS.md` for a map of the code.

## Licence

By contributing you agree that your contribution is licensed under the
Apache-2.0 licence of this project.
