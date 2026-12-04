"""Render every example to docs/images/ with the release binary.

usage: python examples/render.py      (after `cargo build --release`)
"""
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))
OUT = os.path.join(ROOT, "docs", "images")

# Example -> extra options (view and size).
VIEWS = {
    "mast": ["--size", "600x800"],
    "figure": ["--size", "600x800"],
}


def main():
    os.makedirs(OUT, exist_ok=True)
    names = sorted(f[:-5] for f in os.listdir(os.path.join(ROOT, "examples")) if f.endswith(".clay"))
    for n in names:
        args = [EXE, "run", f"examples/{n}.clay", "-o", os.path.join(OUT, f"{n}.png")] + VIEWS.get(n, [])
        r = subprocess.run(args, cwd=ROOT, capture_output=True, text=True)
        print(r.stdout + r.stderr, end="")
        if r.returncode != 0:
            sys.exit(1)
    # A four-view sheet, a drawing and a turntable for the README.
    for args in (
        ["render", "examples/bracket.clay", "--view", "4", "-o", os.path.join(OUT, "bracket-4view.png")],
        ["drawing", "examples/bracket.clay", "-o", os.path.join(OUT, "bracket-drawing.svg")],
        ["turntable", "examples/vase.clay", "--frames", "36", "--size", "360x360", "-o", os.path.join(ROOT, "out", "vase-turntable")],
    ):
        r = subprocess.run([EXE] + args, cwd=ROOT, capture_output=True, text=True)
        print(r.stdout + r.stderr, end="")
        if r.returncode != 0:
            sys.exit(1)
    os.replace(os.path.join(ROOT, "out", "vase-turntable", "turntable.png"), os.path.join(OUT, "vase-turntable.png"))


if __name__ == "__main__":
    main()
