"""Independent check of exported files with trimesh.

usage: python bench/verify_exports.py FILE...

For every mesh in STL, OBJ, GLB and 3MF files prints triangle count,
watertightness, winding consistency and volume. STEP files are checked
structurally: every #reference must point at a defined entity and the
number of closed shells is reported. Exits with 1 if any check fails.
"""
import re
import sys

import trimesh


def check_mesh(path):
    ok = True
    loaded = trimesh.load(path, process=False, force=None)
    meshes = list(loaded.geometry.items()) if isinstance(loaded, trimesh.Scene) else [("mesh", loaded)]
    for name, m in meshes:
        m = m.copy()
        if path.lower().endswith(".stl"):
            m.merge_vertices()  # STL stores separate triangles
        good = m.is_watertight and m.is_winding_consistent and m.volume > 0
        ok &= good
        print(f"{path}: {name}: {len(m.faces)} triangles, watertight={m.is_watertight}, "
              f"winding_consistent={m.is_winding_consistent}, volume={m.volume:.6g}")
    return ok


def check_step(path):
    text = open(path, encoding="ascii").read()
    defined = set(int(x) for x in re.findall(r"^#(\d+)=", text, re.M))
    data = text.split("DATA;", 1)[1]
    used = set(int(x) for x in re.findall(r"#(\d+)", re.sub(r"^#\d+=", "", data, flags=re.M)))
    missing = used - defined
    shells = len(re.findall(r"CLOSED_SHELL", text))
    faces = len(re.findall(r"ADVANCED_FACE", text))
    ok = not missing and shells > 0 and text.startswith("ISO-10303-21;") and text.rstrip().endswith("END-ISO-10303-21;")
    print(f"{path}: {len(defined)} entities, {shells} closed shells, {faces} faces, "
          f"unresolved references={len(missing)}")
    return ok


def main():
    ok = True
    for p in sys.argv[1:]:
        if p.lower().endswith((".step", ".stp")):
            ok &= check_step(p)
        else:
            ok &= check_mesh(p)
    print("ALL OK" if ok else "FAILED")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
