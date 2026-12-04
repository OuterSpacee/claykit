"""Drive the claykit MCP servers with the official MCP Python SDK client
(`pip install mcp`): the native binary (`claykit mcp`) and the npm package
on the WebAssembly build (`node npm/bin/claykit.js mcp`, which is what
`npx claykit mcp` runs).

For each server: initialize, list the tools, read the spec, lint a script
with an overlap, run a model that imports a mesh and writes files, render
a PNG, inspect the written STL, and check a failing script. The two servers
must give the same tool list and the same text and bytes.

Usage: python bench/mcp_session.py
"""
import asyncio
import base64
import os
import shutil
import sys
import tempfile

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))
SERVERS = {
    "native": StdioServerParameters(command=EXE, args=["mcp"]),
    "npm (wasm)": StdioServerParameters(command="node", args=[os.path.join(ROOT, "npm", "bin", "claykit.js"), "mcp"]),
}

MODEL = """set seg = 48
let peg = import("peg.stl")
part plate = box(40, 30, 5) - cyl(4, 20).move(z=-5) - peg.move(12, 0, 2)
assert plate.closed
"""
OVERLAP = "part a = box(20, 20, 10)\npart b = cyl(5, 30).move(5, 0, 0)\n"


def texts(r):
    return "".join(c.text for c in r.content if c.type == "text")


async def session(name, params, work):
    out = {}
    os.makedirs(work, exist_ok=True)
    params.cwd = work
    async with stdio_client(params) as (read, write):
        async with ClientSession(read, write) as s:
            init = await s.initialize()
            out["server"] = f"{init.server_info.name} {init.server_info.version}"
            tools = await s.list_tools()
            out["tools"] = sorted(t.name for t in tools.tools)
            out["spec"] = texts(await s.call_tool("spec", {}))
            out["lint clean"] = texts(await s.call_tool("lint", {"source": "part a = cube(10)\n"}))
            out["lint overlap"] = texts(await s.call_tool("lint", {"source": OVERLAP}))
            # A mesh for the model to import.
            r = await s.call_tool("run", {"source": "part peg = cyl(3, 6, seg=24)\n", "outputs": ["peg.stl"]})
            assert not r.is_error, texts(r)
            r = await s.call_tool("run", {"source": MODEL, "outputs": ["plate.stl", "plate.step", "plate.png"]})
            assert not r.is_error, texts(r)
            out["run"] = texts(r)
            r = await s.call_tool("render", {"source": MODEL, "view": "4"})
            img = [c for c in r.content if c.type == "image"]
            assert img and img[0].mime_type == "image/png"
            out["render bytes"] = len(base64.b64decode(img[0].data))
            out["render png"] = base64.b64decode(img[0].data)
            out["inspect"] = texts(await s.call_tool("inspect", {"path": "plate.stl"}))
            r = await s.call_tool("run", {"source": "part a = cub(10)\n"})
            out["error"] = (r.is_error, texts(r))
            r = await s.call_tool("inspect", {"path": "missing.stl"})
            out["missing"] = (r.is_error, texts(r))
            out["files"] = {f: open(os.path.join(work, f), "rb").read() for f in ["peg.stl", "plate.stl", "plate.step", "plate.png"]}
    return out


async def main():
    tmp = tempfile.mkdtemp(prefix="claykit-mcp-")
    results = {}
    for name, params in SERVERS.items():
        results[name] = await session(name, params, os.path.join(tmp, name.split()[0]))
        r = results[name]
        print(f"== {name}: {r['server']}, tools {', '.join(r['tools'])}")
        print(f"   spec: {len(r['spec'])} chars; lint clean: {r['lint clean']!r}")
        print(f"   lint overlap: {r['lint overlap'].strip()}")
        print("   run: " + r["run"].strip().replace("\n", "\n        "))
        print(f"   render: PNG of {r['render bytes']} bytes")
        print(f"   inspect: {r['inspect'].strip()}")
        print(f"   error: {r['error'][0]}, {r['error'][1].splitlines()[0]}")
        print(f"   missing file: {r['missing'][0]}, {r['missing'][1].strip()}")
    a, b = results.values()
    same = True
    for k in ["tools", "spec", "lint clean", "lint overlap", "run", "render png", "inspect", "error", "files"]:
        if a[k] != b[k]:
            same = False
            print(f"DIFFERENT: {k}")
    shutil.rmtree(tmp, ignore_errors=True)
    print("both servers gave identical results" if same else "servers differ")
    sys.exit(0 if same else 1)


if __name__ == "__main__":
    asyncio.run(main())
