"""Check that the native binary and the WebAssembly build write identical files.

usage: python bench/same_bytes.py     (after `cargo build --release` and
                                       `node npm/build.js`; needs Node)
Runs every example through both and compares every output format.
"""
import shutil
import atexit
import filecmp
import os
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))
NODE_CLI = os.path.join(ROOT, "npm", "bin", "claykit.js")


def main():
    tmp = tempfile.mkdtemp(prefix="claykit-same-")
    atexit.register(shutil.rmtree, tmp, ignore_errors=True)  # do not leave the outputs in the temp folder
    ok = True
    for f in sorted(os.listdir(os.path.join(ROOT, "examples"))):
        if not f.endswith(".clay"):
            continue
        src = os.path.join(ROOT, "examples", f)
        outs = {}
        for tag, cmd in (("native", [EXE]), ("wasm", ["node", NODE_CLI])):
            files = [os.path.join(tmp, f"{f[:-5]}.{tag}.{e}") for e in ("stl", "obj", "glb", "3mf", "step", "png", "svg")]
            r = subprocess.run(cmd + ["run", src] + sum([["-o", p] for p in files], []), capture_output=True, text=True)
            if r.returncode != 0:
                sys.exit(f"{tag} failed on {f}:\n{r.stdout}{r.stderr}")
            outs[tag] = files
        same = all(filecmp.cmp(a, b, shallow=False) for a, b in zip(outs["native"], outs["wasm"]))
        ok &= same
        print(f"{f:<16} {'identical' if same else 'DIFFERENT'}")
    print("ALL IDENTICAL" if ok else "FAILED")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
