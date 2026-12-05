# claykit and headless Blender on the same models

Measured by `python bench/vs_blender.py --runs 5` on 2026-12-04.

- Machine: Intel(R) Core(TM) i9-10900K CPU @ 3.70GHz, Windows 11
- claykit 0.1.0, release build; Blender 5.2.2 LTS
- Each case is described once in `bench/vs_blender.py` and given to both tools with the same
  primitives, facet counts and positions. claykit runs `claykit run case.clay -o case.stl`.
  Blender runs `blender -b --factory-startup --python bench/blender_case.py`, which builds the
  solids with `bmesh`, adds one Boolean modifier per step (collection operand, so all solids of a
  step are cut or joined in one operation) and writes the STL with its built-in exporter.
  Blender is measured once per boolean solver: Exact, Manifold and Float.
- Time is wall-clock for the whole process, from start to exit with the STL written: median of 5
  runs after one warm-up run, so program files are already in the file cache. Memory is the peak
  working set of the process (median).
- "In script" is the part of Blender's time spent inside the Python script (building, boolean,
  export); the rest is Blender starting and quitting.
- Both STL files are read back with `claykit info`. "Closed" means every edge is shared by exactly
  two triangles with consistent winding.

## Size on disk

| | Bytes | Files |
|---|---:|---:|
| `claykit.exe` | 1,060,352 | 1 |
| Blender install folder | 943,587,045 | 6,525 |

## Results

### cube: a 20 mm cube (start-up cost) (1 solid)

| Tool | Time | Fastest - slowest | In script | Peak memory | Triangles | Closed | Volume | STL bytes |
|---|---:|---:|---:|---:|---:|---|---:|---:|
| claykit | 8 ms | 8 ms - 9 ms |  | 4.6 MiB | 12 | yes | 8,000.000 | 684 |
| Blender EXACT | 2,525 ms | 2,295 ms - 2,771 ms | 3 ms | 197.0 MiB | 12 | yes | 8,000.000 | 684 |

### bracket: L bracket: plate + wall, 6 holes (8 solids)

| Tool | Time | Fastest - slowest | In script | Peak memory | Triangles | Closed | Volume | STL bytes |
|---|---:|---:|---:|---:|---:|---|---:|---:|
| claykit | 68 ms | 67 ms - 69 ms |  | 7.7 MiB | 3,128 | yes | 80,923.743 | 156,484 |
| Blender EXACT | 2,875 ms | 2,833 ms - 2,898 ms | 561 ms | 281.0 MiB | 1,594 | yes | 80,923.743 | 79,784 |
| Blender MANIFOLD | 2,643 ms | 2,234 ms - 2,696 ms | 23 ms | 203.0 MiB | 1,590 | yes | 80,923.743 | 79,584 |
| Blender FLOAT | 2,443 ms | 2,201 ms - 2,594 ms | 56 ms | 199.7 MiB | 1,612 | no | 71,662.738 | 80,684 |

### board: panel, 24 blind holes flush with 4 faces (25 solids)

| Tool | Time | Fastest - slowest | In script | Peak memory | Triangles | Closed | Volume | STL bytes |
|---|---:|---:|---:|---:|---:|---|---:|---:|
| claykit | 86 ms | 86 ms - 90 ms |  | 7.1 MiB | 2,362 | yes | 5,674,579.810 | 118,184 |
| Blender EXACT | 2,785 ms | 2,697 ms - 2,812 ms | 623 ms | 255.6 MiB | 2,658 | yes | 5,674,579.810 | 132,984 |
| Blender MANIFOLD | 2,166 ms | 2,150 ms - 2,177 ms | 32 ms | 205.3 MiB | 2,500 | yes | 5,674,579.810 | 125,084 |
| Blender FLOAT | 2,249 ms | 2,216 ms - 2,323 ms | 114 ms | 206.5 MiB | 4,238 | no | 5,652,888.660 | 215,884 |

### mast: lattice mast, 148 beams joined (148 solids)

| Tool | Time | Fastest - slowest | In script | Peak memory | Triangles | Closed | Volume | STL bytes |
|---|---:|---:|---:|---:|---:|---|---:|---:|
| claykit | 742 ms | 740 ms - 765 ms |  | 10.6 MiB | 3,874 | yes | 692.958 | 193,784 |
| Blender EXACT | 7,346 ms | 7,310 ms - 8,152 ms | 5,217 ms | 403.9 MiB | 6,776 | yes | 692.954 | 338,884 |
| Blender MANIFOLD | 2,403 ms | 2,257 ms - 3,041 ms | 141 ms | 232.2 MiB | 5,286 | yes | 692.954 | 264,384 |
| Blender FLOAT | 2,970 ms | 2,770 ms - 3,316 ms | 781 ms | 225.5 MiB | 2,241 | no | 130.578 | 125,184 |

### lamp: lamp shade, hollow sphere minus 280 holes (282 solids)

| Tool | Time | Fastest - slowest | In script | Peak memory | Triangles | Closed | Volume | STL bytes |
|---|---:|---:|---:|---:|---:|---|---:|---:|
| claykit | 3,322 ms | 3,261 ms - 3,369 ms |  | 86.6 MiB | 92,780 | yes | 732,728.323 | 4,639,084 |
| Blender EXACT | 16,097 ms | 15,986 ms - 16,148 ms | 14,078 ms | 1,968.2 MiB | 66,034 | yes | 732,728.456 | 3,301,784 |
| Blender MANIFOLD | 2,913 ms | 2,876 ms - 2,926 ms | 937 ms | 372.0 MiB | 66,034 | yes | 732,728.460 | 3,301,784 |
| Blender FLOAT | 15,936 ms | 15,810 ms - 16,363 ms | 13,964 ms | 349.7 MiB | 65,970 | no | 717,936.508 | 3,298,584 |
