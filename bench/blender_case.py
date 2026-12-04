"""Build one benchmark case inside Blender and export it as STL.

Run by bench/vs_blender.py, not by hand:

    blender -b --factory-startup --python bench/blender_case.py -- case.json out.stl SOLVER

case.json describes the model with the same primitives, sizes and positions
that the matching .clay script gives to claykit:

    {"base": prim, "steps": [{"op": "difference" | "union", "items": [prim, ...]}]}
    prim = {"kind": "box" | "cyl" | "sphere", "size": [...], "seg": n, "matrix": [16 floats, row-major]}

Every step is one Boolean modifier with a collection operand (all its solids
in one operation), evaluated when the STL exporter applies the modifiers.
SOLVER is one of Blender's boolean solvers (EXACT, MANIFOLD, FLOAT).
"""
import json
import math
import sys
import time

import bmesh
import bpy
from mathutils import Matrix

T0 = time.perf_counter()


def make(prim, name, collection):
    bm = bmesh.new()
    kind, size = prim["kind"], prim["size"]
    pre = Matrix.Identity(4)
    if kind == "box":
        bmesh.ops.create_cube(bm, size=1.0)
        pre = Matrix.Diagonal((size[0], size[1], size[2], 1.0))
    elif kind == "cyl":
        r, h = size
        bmesh.ops.create_cone(bm, cap_ends=True, cap_tris=True, segments=prim["seg"],
                              radius1=r, radius2=r, depth=h)
        # Blender starts the circle on +Y, claykit on +X: turn it so both
        # tools get the same vertices.
        pre = Matrix.Rotation(-math.pi / 2, 4, "Z")
    elif kind == "sphere":
        bmesh.ops.create_uvsphere(bm, u_segments=prim["seg"], v_segments=prim["seg"] // 2, radius=size[0])
        pre = Matrix.Rotation(-math.pi / 2, 4, "Z")
    else:
        raise SystemExit(f"unknown primitive {kind}")
    m = prim["matrix"]
    bm.transform(Matrix([m[0:4], m[4:8], m[8:12], m[12:16]]) @ pre)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    collection.objects.link(obj)
    return obj


def main():
    case_path, out_path, solver = sys.argv[sys.argv.index("--") + 1:][:3]
    case = json.load(open(case_path))
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    scene = bpy.context.scene
    base = make(case["base"], "base", scene.collection)
    for i, step in enumerate(case["steps"]):
        # The operands live in a collection that is not linked to the scene,
        # so only the result is exported.
        coll = bpy.data.collections.new(f"step{i}")
        for j, prim in enumerate(step["items"]):
            make(prim, f"s{i}_{j}", coll)
        mod = base.modifiers.new(f"bool{i}", "BOOLEAN")
        mod.operation = step["op"].upper()
        mod.operand_type = "COLLECTION"
        mod.collection = coll
        mod.solver = solver
    bpy.ops.wm.stl_export(filepath=out_path, apply_modifiers=True)
    print(f"BENCH inner_ms={(time.perf_counter() - T0) * 1000:.1f}", flush=True)


main()
