# Benchmark results

Measured by `python bench/bench.py --runs 3 --long` on 2026-12-04; the `knot.clay` row was added on 2026-12-05 with the same timer (three runs, median); the three size rows and the `vase.clay` row were measured again on 2026-12-11 after the loft change.

- Machine: Intel(R) Core(TM) i9-10900K CPU @ 3.70GHz, Windows 11
- Toolchain: rustc 1.99.0 (b940084d7 2026-09-28)
- Times are wall-clock for the whole `claykit` process (median of the runs), single-threaded.

| Size | Bytes |
|---|---:|
| native binary `claykit.exe` (release) | 1,086,976 |
| WebAssembly module | 929,326 |
| WebAssembly module, gzip -9 | 356,277 |

Language reference (`claykit spec`): 1,652 characters, 598 (cl100k_base), 596 (o200k_base) tokens.

| Task | Time | Result (first part) |
|---|---:|---|
| check examples/blob_tube.clay | 1,177 ms | 28510 triangles, closed |
| check examples/board.clay | 82 ms | 2424 triangles, closed |
| check examples/bracket.clay | 254 ms | 3110 triangles, closed |
| check examples/disc.clay | 289 ms | 2480 triangles, closed |
| check examples/knot.clay | 4,792 ms | 32330 triangles, closed |
| check examples/lamp.clay | 2,688 ms | 91450 triangles, closed |
| check examples/mast.clay | 671 ms | 4066 triangles, closed |
| check examples/mount.clay | 674 ms | 8658 triangles, closed |
| check examples/pipe.clay | 186 ms | 3186 triangles, closed |
| check examples/rounds.clay | 140 ms | 2228 triangles, closed |
| check examples/vase.clay | 4,195 ms | 12382 triangles, closed |
| mast, 12 tiers, 148 beams joined one at a time | 1,144 ms | 3066 triangles, closed |
| board, 24 blind holes drilled one at a time | 254 ms | 2998 triangles, closed |
| lamp shade with 100 holes | 971 ms | 44182 triangles, closed |
| lamp shade, 280 holes cut one statement at a time | 2,673 ms | 91450 triangles, closed |
| 100 seeded boards, 24 blind holes each, one statement per hole | 23,854 ms | 100 of 100 closed, total of 100 runs |
| lamp shade, 280 cuts with an assert after each (1 run) | 54,237 ms | 91810 triangles, closed |
| boolean fuzz, 60,000 random cases (1 run) | 197,856 ms | all valid, volume identities hold |
| render bracket, 800x600 PNG | 622 ms | evaluation + render |
| turntable disc, 24 frames 480x360 + APNG | 2,000 ms | evaluation + 25 files |
| pipe: STL + OBJ + GLB + 3MF + STEP | 229 ms | evaluation + 5 exports |
| drawing bracket, SVG | 548 ms | evaluation + drawing |
