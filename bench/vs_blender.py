"""Run the same models through claykit and headless Blender and compare.

usage: python bench/vs_blender.py [--blender PATH] [--runs N] [--only NAME,...]
                                  [--keep DIR] [--out bench/VS_BLENDER.md]

Each case is described once (primitives, sizes, positions, boolean steps)
and written out twice: as a .clay script for claykit and as a JSON file that
bench/blender_case.py turns into Blender objects and Boolean modifiers. Both
tools start as a new process, build the model and write a binary STL. For
every run this script records the wall-clock time of the whole process and
its peak memory (peak working set on Windows, maximum resident set size
elsewhere), then reads both STL files back with `claykit info` to compare
triangle count, closedness and volume.

Blender is run once per boolean solver it offers (EXACT, MANIFOLD, FLOAT) as
`blender -b --factory-startup --python bench/blender_case.py -- ...`.

Needs Python's standard library, a release build of claykit and Blender
(--blender, the BLENDER environment variable, PATH, or the default install
folder on Windows).
"""
import atexit
import argparse
import datetime
import glob
import json
import math
import os
import platform
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))
BLENDER_SCRIPT = os.path.join(ROOT, "bench", "blender_case.py")
SOLVERS = ["EXACT", "MANIFOLD", "FLOAT"]


# ---------------------------------------------------------------- cases

def prim(kind, size, seg=None, *steps):
    """A solid centred on the origin, then moved by `steps`:
    ("rx" | "ry" | "rz", degrees) or ("t", x, y, z), applied in order."""
    return {"kind": kind, "size": list(size), "seg": seg, "steps": list(steps)}


def box(x, y, z, *steps):
    return prim("box", (x, y, z), None, *steps)


def cyl(r, h, seg, *steps):
    return prim("cyl", (r, h), seg, *steps)


def sphere(r, seg, *steps):
    return prim("sphere", (r,), seg, *steps)


def case_cube():
    return {"base": box(20, 20, 20), "steps": []}


def case_bracket():
    """L-shaped bracket: plate and wall joined, six holes drilled through."""
    holes = [cyl(3.2, 20, 64, ("t", sx * 45, sy * 25 + 5, 3)) for sx in (-1, 1) for sy in (-1, 1)]
    holes += [cyl(3.2, 20, 64, ("rx", 90), ("t", sx * 30, -37, 28)) for sx in (-1, 1)]
    return {"base": box(120, 80, 6, ("t", 0, 0, 3)),
            "steps": [{"op": "union", "items": [box(120, 6, 40, ("t", 0, -37, 20))]},
                      {"op": "difference", "items": holes}]}


def case_board(seed=1):
    """Cabinet panel with 24 blind holes on four faces; every hole starts
    exactly on a face of the panel (the cap of the drill is flush with it)."""
    r = random.Random(seed)
    holes = []
    for _ in range(24):
        face = r.randrange(4)
        x, y, z = round(r.uniform(-276, 276), 3), round(r.uniform(-274, 274), 3), round(r.uniform(5, 13), 3)
        holes.append([cyl(4, 9, 25, ("t", x, y, 4.5)),
                      cyl(4, 9, 25, ("t", x, y, 13.5)),
                      cyl(4, 9, 25, ("rx", -90), ("t", x, -275.5, z)),
                      cyl(4, 9, 25, ("ry", 90), ("t", -277.5, y, z))][face])
    return {"base": box(564, 560, 18, ("t", 0, 0, 9)), "steps": [{"op": "difference", "items": holes}]}


def case_mast(tiers=12):
    """Lattice mast: four posts and, per tier and side, two crossed braces
    and a ring beam. 148 overlapping beams joined into one solid."""
    t, a, h = 0.6, 5.0, 8.0
    length = math.hypot(2 * a, h)
    tilt = math.degrees(math.atan2(h, 2 * a))

    def post(sx, sy):
        return box(t, t, tiers * h, ("t", sx * a, sy * a, tiers * h / 2))

    beams = [post(1, -1), post(-1, -1), post(-1, 1)]
    for k in range(tiers):
        for face in range(4):
            for s in (1, -1):
                beams.append(box(length, t, t, ("ry", s * tilt), ("t", 0, a, k * h + h / 2), ("rz", 90 * face)))
            beams.append(box(2 * a, t, t, ("t", 0, a, (k + 1) * h), ("rz", 90 * face)))
    return {"base": post(1, 1), "steps": [{"op": "union", "items": beams}]}


def case_lamp(n=280):
    """Lamp shade: a 4 mm spherical shell with 280 holes on a Fibonacci sphere."""
    golden = math.pi * (3 - math.sqrt(5))
    holes = []
    for i in range(n):
        z = 1 - 2 * (i + 0.5) / n
        rad = math.sqrt(1 - z * z)
        holes.append(sphere(10.5, 16, ("t", round(148 * rad * math.cos(golden * i), 6),
                                       round(148 * rad * math.sin(golden * i), 6), round(148 * z, 6))))
    return {"base": sphere(150, 96),
            "steps": [{"op": "difference", "items": [sphere(146, 96)]},
                      {"op": "difference", "items": holes}]}


CASES = [
    ("cube", "a 20 mm cube (start-up cost)", case_cube),
    ("bracket", "L bracket: plate + wall, 6 holes", case_bracket),
    ("board", "panel, 24 blind holes flush with 4 faces", case_board),
    ("mast", "lattice mast, 148 beams joined", case_mast),
    ("lamp", "lamp shade, hollow sphere minus 280 holes", case_lamp),
]


# ------------------------------------------------- one case, two formats

def num(v):
    return repr(round(float(v), 9)).removesuffix(".0")


def clay_prim(p):
    k, s = p["kind"], p["size"]
    if k == "box":
        e = f"box({num(s[0])}, {num(s[1])}, {num(s[2])}, center=true)"
    elif k == "cyl":
        e = f"cyl({num(s[0])}, {num(s[1])}, seg={p['seg']}, center=true)"
    else:
        e = f"sphere({num(s[0])}, seg={p['seg']})"
    for st in p["steps"]:
        if st[0] == "t":
            e += f".move({num(st[1])}, {num(st[2])}, {num(st[3])})"
        else:
            e += f".rotate({st[0][1]}={num(st[1])})"
    return e


def clay_script(case):
    lines = ["units mm", f"let s = {clay_prim(case['base'])}"]
    for step in case["steps"]:
        sign = "+" if step["op"] == "union" else "-"
        items = ",\n    ".join(clay_prim(p) for p in step["items"])
        lines.append(f"s = s {sign} [\n    {items}]")
    lines += ["part out = s", "assert out.closed"]
    return "\n".join(lines) + "\n"


def matmul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(4)) for j in range(4)] for i in range(4)]


def matrix(steps):
    m = [[float(i == j) for j in range(4)] for i in range(4)]
    for st in steps:
        if st[0] == "t":
            s = [[1, 0, 0, st[1]], [0, 1, 0, st[2]], [0, 0, 1, st[3]], [0, 0, 0, 1]]
        else:
            c, n = math.cos(math.radians(st[1])), math.sin(math.radians(st[1]))
            s = {"rx": [[1, 0, 0, 0], [0, c, -n, 0], [0, n, c, 0], [0, 0, 0, 1]],
                 "ry": [[c, 0, n, 0], [0, 1, 0, 0], [-n, 0, c, 0], [0, 0, 0, 1]],
                 "rz": [[c, -n, 0, 0], [n, c, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]}[st[0]]
        m = matmul(s, m)
    return [v for row in m for v in row]


def blender_case(case):
    def conv(p):
        return {"kind": p["kind"], "size": p["size"], "seg": p["seg"], "matrix": matrix(p["steps"])}
    return {"base": conv(case["base"]),
            "steps": [{"op": s["op"], "items": [conv(p) for p in s["items"]]} for s in case["steps"]]}


# ------------------------------------------------------- measuring a run

def peak_memory_windows(handle):
    import ctypes
    from ctypes import wintypes

    class Counters(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD),
                    ("PeakWorkingSetSize", ctypes.c_size_t), ("WorkingSetSize", ctypes.c_size_t),
                    ("QuotaPeakPagedPoolUsage", ctypes.c_size_t), ("QuotaPagedPoolUsage", ctypes.c_size_t),
                    ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t), ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
                    ("PagefileUsage", ctypes.c_size_t), ("PeakPagefileUsage", ctypes.c_size_t)]

    c = Counters()
    c.cb = ctypes.sizeof(c)
    fn = ctypes.WinDLL("psapi").GetProcessMemoryInfo
    fn.argtypes = [wintypes.HANDLE, ctypes.POINTER(Counters), wintypes.DWORD]
    fn.restype = wintypes.BOOL
    if not fn(int(handle), ctypes.byref(c), c.cb):
        raise ctypes.WinError()
    return c.PeakWorkingSetSize


def run(args, log):
    """Run a process; return (seconds, peak memory in bytes, exit code, output)."""
    with open(log, "w+", encoding="utf-8", errors="replace") as f:
        t = time.perf_counter()
        p = subprocess.Popen(args, cwd=ROOT, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        if os.name == "nt":
            code = p.wait()
            dt = time.perf_counter() - t
            peak = peak_memory_windows(p._handle)
        else:
            _, status, usage = os.wait4(p.pid, 0)
            dt = time.perf_counter() - t
            code = os.waitstatus_to_exitcode(status)
            p.returncode = code
            peak = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
        f.seek(0)
        return dt, peak, code, f.read()


def mesh_info(path):
    r = subprocess.run([EXE, "info", path, "--json"], capture_output=True, text=True)
    try:
        part = json.loads(r.stdout)["parts"][0]
        return {"triangles": part["triangles"], "closed": part["closed"], "volume": part["volume"],
                "pieces": part.get("pieces"), "bytes": os.path.getsize(path)}
    except (ValueError, KeyError, IndexError):
        return None


def measure(label, args, out, log, runs):
    """One warm-up run, then `runs` timed runs. Returns a result row."""
    times, peaks, inner, text = [], [], [], ""
    for i in range(runs + 1):
        if os.path.exists(out):
            os.remove(out)
        dt, peak, code, text = run(args, log)
        if code != 0 or not os.path.exists(out):
            tail = " | ".join(text.strip().splitlines()[-3:])
            print(f"  {label:<18} FAILED (exit {code}): {tail}", flush=True)
            return {"tool": label, "failed": f"exit code {code}"}
        if i == 0:
            continue
        times.append(dt)
        peaks.append(peak)
        for line in text.splitlines():
            if line.startswith("BENCH inner_ms="):
                inner.append(float(line.split("=")[1]) / 1000)
    row = {"tool": label, "time": statistics.median(times), "min": min(times), "max": max(times),
           "peak": statistics.median(peaks), "inner": statistics.median(inner) if inner else None,
           "mesh": mesh_info(out)}
    m = row["mesh"] or {}
    print(f"  {label:<18} {row['time'] * 1000:8.0f} ms  {row['peak'] / 2**20:7.1f} MiB  "
          f"{m.get('triangles')} triangles, closed={m.get('closed')}, volume={m.get('volume')}", flush=True)
    return row


# ---------------------------------------------------------------- report

def find_blender(arg):
    cands = [arg, os.environ.get("BLENDER"), shutil.which("blender")]
    if os.name == "nt":
        for base in (os.environ.get("ProgramFiles"), os.environ.get("ProgramW6432")):
            if base:
                cands += sorted(glob.glob(os.path.join(base, "Blender Foundation", "Blender *", "blender.exe")), reverse=True)
    for c in cands:
        if c and os.path.isfile(c):
            return os.path.abspath(c)
    sys.exit("Blender not found: pass --blender PATH or set BLENDER")


def folder_size(path):
    total = files = 0
    for d, _, names in os.walk(path):
        for n in names:
            try:
                total += os.path.getsize(os.path.join(d, n))
                files += 1
            except OSError:
                pass
    return total, files


def ms(t):
    return f"{t * 1000:,.0f} ms"


def mib(b):
    return f"{b / 2**20:,.1f} MiB"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--blender")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--only", help="comma-separated case names")
    ap.add_argument("--keep", help="folder to keep the generated case files and STL outputs in")
    ap.add_argument("--out", default=os.path.join(ROOT, "bench", "VS_BLENDER.md"))
    a = ap.parse_args()
    if not os.path.isfile(EXE):
        sys.exit("build claykit first: cargo build --release -p claykit-cli")
    blender = find_blender(a.blender)
    version = subprocess.run([blender, "--version"], capture_output=True, text=True).stdout.splitlines()[0].strip()
    work = a.keep or tempfile.mkdtemp(prefix="claykit-vs-blender-")
    if not a.keep:
        atexit.register(shutil.rmtree, work, ignore_errors=True)  # do not leave the outputs in the temp folder
    os.makedirs(work, exist_ok=True)
    only = set(a.only.split(",")) if a.only else None
    results = []
    for name, title, build in CASES:
        if only and name not in only:
            continue
        case = build()
        clay = os.path.join(work, name + ".clay")
        spec = os.path.join(work, name + ".json")
        open(clay, "w").write(clay_script(case))
        json.dump(blender_case(case), open(spec, "w"))
        solids = 1 + sum(len(s["items"]) for s in case["steps"])
        print(f"{name}: {title} ({solids} solids)", flush=True)
        rows = [measure("claykit", [EXE, "run", clay, "-o", os.path.join(work, name + "-claykit.stl")],
                        os.path.join(work, name + "-claykit.stl"), os.path.join(work, "log.txt"), a.runs)]
        for solver in SOLVERS if case["steps"] else SOLVERS[:1]:
            out = os.path.join(work, f"{name}-blender-{solver.lower()}.stl")
            rows.append(measure(f"Blender {solver}",
                                [blender, "-b", "--factory-startup", "--python-exit-code", "1",
                                 "--python", BLENDER_SCRIPT, "--", spec, out, solver],
                                out, os.path.join(work, "log.txt"), a.runs))
        results.append((name, title, solids, rows))

    blender_bytes, blender_files = folder_size(os.path.dirname(blender))
    cpu = platform.processor() or platform.machine()
    if os.name == "nt":
        try:
            cpu = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Processor).Name"],
                                 capture_output=True, text=True).stdout.strip() or cpu
        except OSError:
            pass
    ck_version = subprocess.run([EXE, "--version"], capture_output=True, text=True).stdout.strip()
    L = [
        "# claykit and headless Blender on the same models",
        "",
        f"Measured by `python bench/vs_blender.py --runs {a.runs}` on {datetime.date.today().isoformat()}.",
        "",
        f"- Machine: {cpu}, {platform.system()} {platform.release()}",
        f"- {ck_version}, release build; {version}",
        "- Each case is described once in `bench/vs_blender.py` and given to both tools with the same",
        "  primitives, facet counts and positions. claykit runs `claykit run case.clay -o case.stl`.",
        "  Blender runs `blender -b --factory-startup --python bench/blender_case.py`, which builds the",
        "  solids with `bmesh`, adds one Boolean modifier per step (collection operand, so all solids of a",
        "  step are cut or joined in one operation) and writes the STL with its built-in exporter.",
        "  Blender is measured once per boolean solver: Exact, Manifold and Float.",
        f"- Time is wall-clock for the whole process, from start to exit with the STL written: median of {a.runs}",
        "  runs after one warm-up run, so program files are already in the file cache. Memory is the peak",
        "  working set of the process (median).",
        "- \"In script\" is the part of Blender's time spent inside the Python script (building, boolean,",
        "  export); the rest is Blender starting and quitting.",
        "- Both STL files are read back with `claykit info`. \"Closed\" means every edge is shared by exactly",
        "  two triangles with consistent winding.",
        "",
        "## Size on disk",
        "",
        "| | Bytes | Files |",
        "|---|---:|---:|",
        f"| `{os.path.basename(EXE)}` | {os.path.getsize(EXE):,} | 1 |",
        f"| Blender install folder | {blender_bytes:,} | {blender_files:,} |",
        "",
        "## Results",
        "",
    ]
    for name, title, solids, rows in results:
        L += [f"### {name}: {title} ({solids} solid{'s' if solids != 1 else ''})", "",
              "| Tool | Time | Fastest - slowest | In script | Peak memory | Triangles | Closed | Volume | STL bytes |",
              "|---|---:|---:|---:|---:|---:|---|---:|---:|"]
        for r in rows:
            if "failed" in r:
                L.append(f"| {r['tool']} | failed ({r['failed']}) | | | | | | | |")
                continue
            m = r["mesh"]
            mesh = (f"{m['triangles']:,} | {'yes' if m['closed'] else 'no'} | {m['volume']:,.3f} | {m['bytes']:,}"
                    if m else "unreadable | | | ")
            inner = ms(r["inner"]) if r["inner"] is not None else ""
            L.append(f"| {r['tool']} | {ms(r['time'])} | {ms(r['min'])} - {ms(r['max'])} | {inner} | {mib(r['peak'])} | {mesh} |")
        L.append("")
    open(a.out, "w", encoding="utf-8").write("\n".join(L))
    json.dump([{"case": n, "title": t, "solids": s, "rows": rows} for n, t, s, rows in results],
              open(os.path.splitext(a.out)[0] + ".json", "w"), indent=1)
    print(f"\nwrote {a.out}")


if __name__ == "__main__":
    main()
