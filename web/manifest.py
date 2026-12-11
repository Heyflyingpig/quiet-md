#!/usr/bin/env python3
"""The web build's list for the `quiet` command (scripts/publish-downloads.sh --web, crates/cli/src/panel/web.rs):
every file of <built> with its SHA-256 and size, and the size of its brotli copy in <packed> (<file>.br) where
there is one. usage: web/manifest.py <built> <packed> <version>"""
import hashlib, json, os, sys
root, packed, ver = sys.argv[1], sys.argv[2], sys.argv[3]
files, sizes, br = {}, {}, {}
for d, _, names in os.walk(root):
    for n in names:
        p = os.path.join(d, n); rel = os.path.relpath(p, root).replace(os.sep, "/")
        files[rel] = hashlib.sha256(open(p, "rb").read()).hexdigest(); sizes[rel] = os.path.getsize(p)
        b = os.path.join(packed, rel + ".br")
        if os.path.isfile(b): br[rel] = os.path.getsize(b)
s = lambda m: dict(sorted(m.items()))
print(json.dumps({"version": ver, "files": s(files), "sizes": s(sizes), "br": s(br)}, indent=1))
