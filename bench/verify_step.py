"""Check claykit's STEP export with an independent reader (OpenCASCADE via
the `cadquery-ocp` Python wheel).

For every example: export STEP with the release binary, read it with
OpenCASCADE, and check that
  - the file transfers without errors and gives one solid per part,
  - OpenCASCADE's BRepCheck_Analyzer reports the shape as valid,
  - every shell is closed,
  - the volume OpenCASCADE computes matches claykit's volume (within one
    boolean grid step times the surface area),
  - flat regions are single faces (face count well below triangle count).

Organic examples with very many triangles are skipped unless --all is
given: OpenCASCADE's checks take minutes on a file with that many faces.

Usage: python bench/verify_step.py [--all] [example ...]   (needs `pip install cadquery-ocp`)
"""
import shutil
import atexit
import json
import math
import os
import subprocess
import sys
import tempfile

from OCP.BRepCheck import BRepCheck_Analyzer
from OCP.BRep import BRep_Tool
from OCP.BRepGProp import BRepGProp
from OCP.GProp import GProp_GProps
from OCP.GeomAbs import GeomAbs_Plane
from OCP.BRepAdaptor import BRepAdaptor_Surface
from OCP.IFSelect import IFSelect_RetDone
from OCP.STEPControl import STEPControl_Reader
from OCP.TopAbs import TopAbs_FACE, TopAbs_SHELL, TopAbs_SOLID, TopAbs_WIRE
from OCP.TopExp import TopExp_Explorer
from OCP.TopoDS import TopoDS

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))


def count(shape, kind):
    n, ex = 0, TopExp_Explorer(shape, kind)
    while ex.More():
        n += 1
        ex.Next()
    return n


def items(shape, kind):
    ex = TopExp_Explorer(shape, kind)
    while ex.More():
        yield ex.Current()
        ex.Next()


def main():
    tmp = tempfile.mkdtemp(prefix="claykit-step-")
    atexit.register(shutil.rmtree, tmp, ignore_errors=True)  # do not leave the outputs in the temp folder
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    examples = sorted(f for f in os.listdir(os.path.join(ROOT, "examples")) if f.endswith(".clay") and (not args or f[:-5] in args))
    failed = 0
    print(f"{'example':<12} {'solids':>6} {'faces':>7} {'tris':>7} {'holes':>6} {'valid':>6} {'closed':>6} {'volume error':>13} {'allowed':>9}")
    for f in examples:
        src = os.path.join(ROOT, "examples", f)
        out = os.path.join(tmp, f.replace(".clay", ".step"))
        subprocess.run([EXE, "run", src, "-o", out], check=True, capture_output=True)
        info = json.loads(subprocess.run([EXE, "check", src, "--json"], check=True, capture_output=True, text=True).stdout)
        parts = info["parts"]
        tris = sum(p["triangles"] for p in parts)
        if tris > 40000 and "--all" not in sys.argv:
            print(f"{f[:-5]:<12} skipped ({tris} triangles; use --all)", flush=True)
            continue
        r = STEPControl_Reader()
        ok = r.ReadFile(out) == IFSelect_RetDone
        r.TransferRoots()
        shape = r.OneShape()
        solids = list(items(shape, TopAbs_SOLID))
        valid = ok and BRepCheck_Analyzer(shape).IsValid()
        closed = all(BRep_Tool.IsClosed_s(s) for s in items(shape, TopAbs_SHELL))
        faces = list(items(shape, TopAbs_FACE))
        planar = all(BRepAdaptor_Surface(TopoDS.Face(fc)).GetType() == GeomAbs_Plane for fc in faces)
        holes = sum(max(0, count(fc, TopAbs_WIRE) - 1) for fc in faces)
        vol = 0.0
        for s in solids:
            g = GProp_GProps()
            BRepGProp.VolumeProperties_s(s, g, 1e-10)
            vol += g.Mass()
        # OpenCASCADE reads lengths in millimetres.
        mm = {"mm": 1.0, "cm": 10.0, "m": 1000.0, "in": 25.4}[info["units"]]
        want = sum(p["volume"] for p in parts) * mm**3
        rel = abs(vol - want) / max(abs(want), 1e-12)
        # Flat faces may merge triangles whose vertices are up to one boolean
        # grid step q off the face plane, which bounds the volume change by
        # q x area (per part).
        allowed = 1e-8
        for p in parts:
            big = max(max(abs(c) for c in p["bbox"]["min"]), max(abs(c) for c in p["bbox"]["max"]))
            q = 2.0 ** math.ceil(math.log2(big)) / 2**24
            allowed += q * p["area"] / max(abs(want / mm**3), 1e-12)
        good = valid and closed and planar and len(solids) == len(parts) and rel < allowed and len(faces) <= tris
        failed += not good
        print(f"{f[:-5]:<12} {len(solids):>6} {len(faces):>7} {tris:>7} {holes:>6} {str(valid):>6} {str(closed):>6} {rel:>13.2e} {allowed:>9.1e}{'' if good else '  FAILED'}", flush=True)
    print("all STEP files valid" if not failed else f"{failed} STEP files failed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
