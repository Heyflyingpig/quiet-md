"""Shared helpers for the harness scripts.

The fixtures are written in the old layout (`docs/<id>.xml` + `index.json`);
the app moves them to FORMAT 4 when it opens the library, where a document is
a file named after its title in a real folder. `doc_file` finds it there.
"""
import atexit
import os
import shutil
import sys
import tempfile
from pathlib import Path


def scratch_dir(prefix):
    """A temporary folder of the script's own, removed when the script ends, passed or failed (the
    harness runs all day on a shared machine). QUIET_KEEP_TEST_DIRS=1 keeps it and prints where, to
    look at its screenshots and logs."""
    d = Path(tempfile.mkdtemp(prefix=prefix))
    def done():
        if os.environ.get("QUIET_KEEP_TEST_DIRS") == "1": print(f"kept {d}", file=sys.stderr)
        else: shutil.rmtree(d, ignore_errors=True)
    atexit.register(done)
    return d


def docs(lib, ext="xml"):
    """Documents of library `lib` (FORMAT 4), skipping `.quiet`, `.assets` and other hidden entries."""
    lib = Path(lib)
    return sorted(p for p in lib.rglob(f"*.{ext}") if not any(part.startswith(".") for part in p.relative_to(lib).parts))


def doc_file(lib):
    """The one document in `lib`."""
    found = docs(lib)
    assert len(found) == 1, f"expected one document in {lib}, found {found}"
    return found[0]


def as_migrated(tree):
    """`tree` (a fixture in the old layout) with the asset paths the move to FORMAT 4 gives it (`assets/` → `.assets/`)."""
    for el in tree.iter():
        for key in ("src", "href", "path"):
            if el.get(key, "").startswith("assets/"): el.set(key, "." + el.get(key))
    return tree
