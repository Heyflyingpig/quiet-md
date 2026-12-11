"""A big Markdown page (40 MB) is read and parsed off the main thread when opened (Store::markdown_load,
Workspace::load_then_open), in a disposable library with Small.md beside it. Checks what can happen
while the page is being read:

- typing then goes into the page still shown (Small), and Big opens unchanged once it is read;
- another page chosen meanwhile stays: Big does not take over when it is ready;
- Big open in a second window as well (Open in new window): one edit, saved once;
- Big written by another program while it is read: the window takes the new text in, and an edit
  after that is saved on top of it (no conflict, nothing lost);
- quitting while it is read leaves both files as they were.

FDL_BIN: a devtools build. Set BIG_OPEN_CASES to a comma-separated subset of
type,switch,window,external,quit."""
from pathlib import Path
import os
import random
import re
import subprocess
import sys
import threading
import time
from hlib import scratch_dir

here = Path(__file__).resolve().parent
cases = (os.environ.get("BIG_OPEN_CASES") or "type,switch,window,external,quit").split(",")
root = scratch_dir("quiet-big-open-")

R = random.Random(40)
WORDS = "alpha beta gamma delta river garden window paper table answer light water morning evening".split()
para = lambda: " ".join(R.choice(WORDS) for _ in range(60))
BIG = "# Big\n\n" + "".join(f"## Part {i}\n\n{para()}\n\n{para()}\n\n" for i in range(40 * 1024 * 1024 // 900))
SMALL = "# Small\n\nThe small page.\n"


def library():
    lib = root / "source"
    if not lib.exists():
        (lib / ".quiet").mkdir(parents=True)
        (lib / ".quiet" / "preferences.json").write_text('{"english": true, "auto_update": false, "quick_hotkey": false}')
        (lib / "Big.md").write_text(BIG)
        (lib / "Small.md").write_text(SMALL)
    return lib


def run(name, steps, during=None):
    """Runs the steps; `during(lib, log_text)` is called as the log grows, until it returns True."""
    work = root / name
    script = root / f"{name}.txt"
    script.write_text(steps)
    p = subprocess.Popen([sys.executable, str(here / "run.py"), str(script), str(library()), str(work)])
    done = during is None
    while p.poll() is None:
        time.sleep(0.02)
        if not done and (work / "log").exists():
            done = bool(during(work / "lib", (work / "log").read_text(errors="replace")))
    log = (work / "log").read_text(errors="replace")
    assert p.returncode == 0, f"{name}: run failed\n{log[-2000:]}"
    return work / "lib", log


def check(cond, what):
    print(("PASS " if cond else "FAIL ") + what, flush=True)
    if not cond:
        sys.exit(1)


START = "wait 800\nrow Small\nwait 600\nshowing Small\n"

if "type" in cases:
    # Big chosen, then keys at once: they land in Small, still on screen; Big opens as it is.
    lib, log = run("type", START + "row Big\ntype zz\nwait 2500\nshowing Big\nwait 2500\n")
    check("zz" in (lib / "Small.md").read_text(), "type: the keys went into the page on screen")
    check((lib / "Big.md").read_text() == BIG, "type: Big opened and is unchanged")

if "switch" in cases:
    lib, log = run("switch", START + "row Big\nrow Small\nwait 2500\nshowing Small\n")
    check("showing \"Small\"" in log, "switch: the page chosen meanwhile stays")
    check((lib / "Big.md").read_text() == BIG, "switch: Big unchanged")

if "window" in cases:
    steps = START + ("row Big\nwait 2500\nshowing Big\nrrow Big\nwait 300\nrow Open in new window\nwait 2500\nwindows 2\n"
                     "window 1\nshowing Big\ntype qq\nwait 3000\nwindow 0\nshowing Big\nwait 500\n")
    lib, log = run("window", steps)
    text = (lib / "Big.md").read_text()
    check(text.count("qq") == 1 and len(text) == len(BIG) + 2, "window: the edit in the second window saved once")

if "external" in cases:
    # Written outside as soon as Big is chosen, while it is being read.
    extra = "\nWritten by another program.\n"
    def during(lib, log):
        if len(re.findall(r'devtools: row "Big"', log)) >= 1:
            with open(lib / "Big.md", "a") as f:
                f.write(extra)
            return True
    steps = START + "row Big\nwait 6000\nshowing Big\ntype ww\nwait 3000\n"
    lib, log = run("external", steps, during)
    text = (lib / "Big.md").read_text()
    check(text.endswith(extra.rstrip("\n") + "\n") or extra.strip() in text, "external: the outside change is kept")
    check(text.count("ww") == 1, "external: the edit after it is saved on top of it")
    check("保存失败" not in log and "Saving failed" not in log, "external: no save conflict")

if "quit" in cases:
    lib, log = run("quit", START + "row Big\nwait 50\n")
    check((lib / "Big.md").read_text() == BIG and (lib / "Small.md").read_text() == SMALL, "quit: both files as they were")

print("big_open: all passed", root)
