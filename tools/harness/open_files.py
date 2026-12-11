"""A Markdown file opened from the Finder or the Explorer (Quiet started with its path) comes up alone,
in one window, showing that file (#523): never a second window with the page read last beside it.

Against one scratch library, each a launch of its own:
  1. nothing named: the main window, on the page read last (Alpha);
  2. a file from outside the library: its window alone;
  3. another file from that folder, the first now the page read last: that one alone;
  4. the same file again, it being the page read last itself: alone;
  5. a Markdown file inside the library: the main window, showing it.

Build with --release --features devtools. FDL_BIN selects another build.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
binary = os.environ.get("FDL_BIN") or str(here.parent.parent / "target" / "release" / "quiet_md")
work = scratch_dir("quiet-open-files-")
ids = ["aaaaaaaa-0000-0000-0000-000000000001", "aaaaaaaa-0000-0000-0000-000000000002"]
lib = work / "lib"
(lib / "docs").mkdir(parents=True)
(lib / "index.json").write_text(json.dumps({i: {"created": 1, "modified": 1, "opened": 2 - n} for n, i in enumerate(ids)}))
(lib / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": "light", "english": True, "seen_version": "0.1.10",
    "auto_update": False, "quick_hotkey": False, "remote_images": False,
}))
for i, title in zip(ids, ["Alpha", "Beta"]):
    (lib / "docs" / (i + ".xml")).write_text(f"<title>{title}</title>\n<p>{title} body</p>\n")
outside = work / "outside" / "codebase-design"
outside.mkdir(parents=True)
for name in ["DESIGN-IT-TWICE", "SKILL", "DEEPENING"]:
    (outside / f"{name}.md").write_text(f"{name.lower()} body\n")


def launch(n, args, steps):
    script = work / f"s{n}.txt"
    script.write_text(steps + "\nquit\n")
    env = {"HOME": os.path.expanduser("~"), "QUIET_MD_HOME": str(lib), "FDL_SCRIPT": str(script),
           "FDL_SHOTS": str(work), "PATH": "/opt/homebrew/bin:/usr/bin:/bin"}
    log = work / f"log{n}"
    code = subprocess.run([binary, *map(str, args)], env=env, cwd=work, stdout=open(log, "w"), stderr=subprocess.STDOUT, timeout=120).returncode
    text = log.read_text(errors="replace")
    if code:
        sys.exit(f"launch {n} {args}: quiet_md exited with {code}\n" + "\n".join(l for l in text.splitlines() if "devtools" in l))
    print(f"{n}: " + " | ".join(l.split("devtools: ", 1)[1] for l in text.splitlines() if "devtools: " in l))


if b"devtools: cannot read" not in open(binary, "rb").read():
    sys.exit(f"{binary} has no script driver: build it with `cargo build --release --features devtools`")
launch(1, [], "wait 2500\nwindows 1\nshowing Alpha")
launch(2, [outside / "SKILL.md"], "wait 2500\nwindows 1\nshowing SKILL\nframe")
launch(3, [outside / "DESIGN-IT-TWICE.md"], "wait 2500\nwindows 1\nshowing DESIGN-IT-TWICE")
launch(4, [outside / "DESIGN-IT-TWICE.md"], "wait 2500\nwindows 1\nshowing DESIGN-IT-TWICE")
inside = lib / "notes"
inside.mkdir(exist_ok=True)
(inside / "Inside.md").write_text("inside body\n")
launch(5, [inside / "Inside.md"], "wait 2500\nwindows 1\nshowing Inside")
shutil.rmtree(work, ignore_errors=True)
print("ok")
