"""Count the tokens of `claykit spec` with real tokenizers.

usage: python bench/spec_tokens.py     (needs `pip install tiktoken`)
"""
import os
import subprocess

import tiktoken

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, "target", "release", "claykit" + (".exe" if os.name == "nt" else ""))
text = subprocess.run([EXE, "spec"], capture_output=True, text=True, check=True).stdout
print(f"{len(text)} characters")
for name in ("cl100k_base", "o200k_base"):
    print(f"{name}: {len(tiktoken.get_encoding(name).encode(text))} tokens")
