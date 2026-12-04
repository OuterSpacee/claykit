"""Measure binary sizes and run times on this machine.

usage: python bench/bench.py [--runs N] [--no-build] [--long] [--out bench/RESULTS.md]

--long adds two slow runs, each timed once: 280 cuts with an assert after
every cut (one boolean per hole), and the 60,000-case boolean fuzz test.

Builds the release binary and the WebAssembly module, then times every
example and a few generated stress scripts with the release binary
(wall-clock time of the whole process, median of N runs). Writes a
Markdown table; every number in the README comes from this file.
Needs only Python's standard library, cargo and the wasm32-unknown-unknown
target; the spec token count also needs `tiktoken` (skipped without it).
"""
import shutil
import atexit
import argparse
import datetime
import gzip
import os
import platform
import random
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))
WASM = os.path.join(ROOT, "target", "wasm32-unknown-unknown", "release", "claykit_wasm.wasm")


def sh(args, **kw):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True, **kw)


def timed(args, runs):
    times, out = [], ""
    for _ in range(runs):
        t = time.perf_counter()
        r = subprocess.run(args, cwd=ROOT, capture_output=True, text=True)
        times.append(time.perf_counter() - t)
        if r.returncode != 0:
            sys.exit(f"failed: {' '.join(args)}\n{r.stdout}{r.stderr}")
        out = r.stdout
    return statistics.median(times), out


def summary(out):
    """First 'part ...' line of a run, shortened."""
    for line in out.splitlines():
        if line.startswith("part "):
            name, rest = line[5:].split(":", 1)
            bits = [b.strip() for b in rest.split(",")]
            tris = next((b for b in bits if b.endswith("triangles")), "")
            closed = "closed" if any(b.startswith("closed") for b in bits) else "NOT closed"
            return f"{tris}, {closed}"
    return ""


def mast_script(tiers):
    s = ("units m\nlet t = 0.6\nlet a = 5\nlet h = 8\nlet l = sqrt((2 * a) ^ 2 + h ^ 2)\n"
         "let tilt = atan2(h, 2 * a)\n" f"let tiers = {tiers}\n"
         "fn post(sx, sy) = box(t, t, tiers * h).move(sx * a, sy * a)\n"
         "fn brace(k, face, s) = box(l, t, t, center=true).rotate(y=s * tilt).move(0, a, k * h + h / 2).rotate(z=90 * face)\n"
         "fn ring(k, face) = box(2 * a, t, t, center=true).move(0, a, (k + 1) * h).rotate(z=90 * face)\n"
         "let mast = post(1, 1)\nmast = mast + post(1, -1)\nmast = mast + post(-1, -1)\nmast = mast + post(-1, 1)\n")
    for k in range(tiers):
        for f in range(4):
            s += f"mast = mast + brace({k}, {f}, 1)\nmast = mast + brace({k}, {f}, -1)\nmast = mast + ring({k}, {f})\n"
    return s + "part mast = mast\nassert mast.closed\n"


def board_script(seed):
    """24 blind holes drilled one statement at a time on four faces."""
    r = random.Random(seed)
    s = "let board = box(564, 560, 18)\nlet drill = cyl(4, 9, seg=25, center=true)\n"
    for _ in range(24):
        face = r.randrange(4)
        x, y, z = r.uniform(-276, 276), r.uniform(-274, 274), r.uniform(5, 13)
        cut = ["drill.move({x}, {y}, 4.5)", "drill.move({x}, {y}, 13.5)",
               "drill.rotate(x=-90).move({x}, -275.5, {z})", "drill.rotate(y=90).move(-277.5, {y}, {z})"][face]
        s += "board = board - " + cut.format(x=round(x, 3), y=round(y, 3), z=round(z, 3)) + "\nassert board.closed\n"
    return s + "part board = board\n"


def lamp_sequential(check_each=False):
    """The lamp shade with every hole cut in its own statement. With
    `check_each`, an assert after every cut forces one boolean per hole."""
    src = lamp_holes(280).split("part lamp")[0]
    src += "let lamp = shell\n"
    for i in range(280):
        src += f"lamp = lamp - sphere(10.5, seg=16).move(spot({i}))\n"
        if check_each:
            src += "assert lamp.closed\n"
    return src + "part lamp = lamp\nassert lamp.genus == n - 1\n"


def lamp_holes(n):
    return open(os.path.join(ROOT, "examples", "lamp.clay")).read().replace("let n = 280", f"let n = {n}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--long", action="store_true", help="also time 280 cuts with an assert after each, one boolean per hole (about a minute, run once)")
    ap.add_argument("--out", default=os.path.join(ROOT, "bench", "RESULTS.md"))
    a = ap.parse_args()
    if not a.no_build:
        print("building ...", flush=True)
        sh(["cargo", "build", "--release", "-p", "claykit-cli"])
        sh(["cargo", "build", "--release", "-p", "claykit-wasm", "--target", "wasm32-unknown-unknown"])
    rows = []
    tmp = tempfile.mkdtemp(prefix="claykit-bench-")
    atexit.register(shutil.rmtree, tmp, ignore_errors=True)  # do not leave the outputs in the temp folder

    def bench(label, args, note=""):
        t, out = timed([EXE] + args, a.runs)
        rows.append((label, t, note or summary(out)))
        print(f"{label:<48} {t * 1000:9.0f} ms  {rows[-1][2]}", flush=True)

    examples = sorted(f for f in os.listdir(os.path.join(ROOT, "examples")) if f.endswith(".clay"))
    for f in examples:
        bench(f"check examples/{f}", ["check", f"examples/{f}"])
    gen = {
        "mast, 12 tiers, 148 beams joined one at a time": mast_script(12),
        "board, 24 blind holes drilled one at a time": board_script(1),
        "lamp shade with 100 holes": lamp_holes(100),
        "lamp shade, 280 holes cut one statement at a time": lamp_sequential(),
    }
    for label, src in gen.items():
        p = os.path.join(tmp, "".join(c if c.isalnum() else "_" for c in label)[:40] + ".clay")
        open(p, "w").write(src)
        bench(label, ["check", p])
    # 100 seeded boards, each with 24 blind holes on four faces, drilled one
    # statement at a time with an assert after every hole (one run each).
    total, ok = 0.0, 0
    for seed in range(1, 101):
        p = os.path.join(tmp, f"board{seed}.clay")
        open(p, "w").write(board_script(seed))
        t, out = timed([EXE, "check", p], 1)
        total += t
        ok += "closed (" in out
    rows.append(("100 seeded boards, 24 blind holes each, one statement per hole", total, f"{ok} of 100 closed, total of 100 runs"))
    print(f"{rows[-1][0]:<48} {total * 1000:9.0f} ms  {rows[-1][2]}", flush=True)
    if a.long:
        p = os.path.join(tmp, "lamp_seq.clay")
        open(p, "w").write(lamp_sequential(check_each=True))
        runs, a.runs = a.runs, 1
        bench("lamp shade, 280 cuts with an assert after each (1 run)", ["check", p])
        a.runs = runs
        sh(["cargo", "test", "--release", "-p", "claykit", "--test", "bool_fuzz", "--no-run"])
        t0 = time.perf_counter()
        r = subprocess.run(["cargo", "test", "--release", "-p", "claykit", "--test", "bool_fuzz", "--", "--ignored"],
                           cwd=ROOT, capture_output=True, text=True, env=dict(os.environ, FUZZ_N="60000"))
        t = time.perf_counter() - t0
        if r.returncode != 0:
            sys.exit("fuzz run failed:\n" + r.stdout + r.stderr)
        rows.append(("boolean fuzz, 60,000 random cases (1 run)", t, "all valid, volume identities hold"))
        print(f"{rows[-1][0]:<48} {t * 1000:9.0f} ms  {rows[-1][2]}", flush=True)
    png = os.path.join(tmp, "b.png")
    bench("render bracket, 800x600 PNG", ["render", "examples/bracket.clay", "-o", png], "evaluation + render")
    bench("turntable disc, 24 frames 480x360 + APNG", ["turntable", "examples/disc.clay", "-o", os.path.join(tmp, "tt")], "evaluation + 25 files")
    outs = [os.path.join(tmp, "p." + e) for e in ("stl", "obj", "glb", "3mf", "step")]
    bench("pipe: STL + OBJ + GLB + 3MF + STEP", ["run", "examples/pipe.clay"] + sum([["-o", o] for o in outs], []), "evaluation + 5 exports")
    bench("drawing bracket, SVG", ["drawing", "examples/bracket.clay", "-o", os.path.join(tmp, "b.svg")], "evaluation + drawing")

    spec = subprocess.run([EXE, "spec"], capture_output=True, text=True).stdout
    try:
        import tiktoken
        tokens = f"{len(tiktoken.get_encoding('cl100k_base').encode(spec))} (cl100k_base), {len(tiktoken.get_encoding('o200k_base').encode(spec))} (o200k_base)"
    except ImportError:
        tokens = "not counted (install tiktoken)"
    native = os.path.getsize(EXE)
    wasm = os.path.getsize(WASM)
    wasm_gz = len(gzip.compress(open(WASM, "rb").read(), 9))
    rustc = sh(["rustc", "--version"]).stdout.strip()
    cpu = platform.processor() or platform.machine()
    if os.name == "nt":
        try:
            cpu = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Processor).Name"],
                                 capture_output=True, text=True).stdout.strip() or cpu
        except OSError:
            pass
    lines = [
        "# Benchmark results",
        "",
        f"Measured by `python bench/bench.py --runs {a.runs}{' --long' if a.long else ''}` on {datetime.date.today().isoformat()}.",
        "",
        f"- Machine: {cpu}, {platform.system()} {platform.release()}",
        f"- Toolchain: {rustc}",
        "- Times are wall-clock for the whole `claykit` process (median of the runs), single-threaded.",
        "",
        "| Size | Bytes |",
        "|---|---:|",
        f"| native binary `{os.path.basename(EXE)}` (release) | {native:,} |",
        f"| WebAssembly module | {wasm:,} |",
        f"| WebAssembly module, gzip -9 | {wasm_gz:,} |",
        "",
        f"Language reference (`claykit spec`): {len(spec):,} characters, {tokens} tokens.",
        "",
        "| Task | Time | Result (first part) |",
        "|---|---:|---|",
    ]
    for label, t, note in rows:
        lines.append(f"| {label} | {t * 1000:,.0f} ms | {note} |")
    open(a.out, "w", encoding="utf-8").write("\n".join(lines) + "\n")
    print(f"\nnative {native:,} bytes, wasm {wasm:,} bytes (gzip {wasm_gz:,})\nwrote {a.out}")


if __name__ == "__main__":
    main()
