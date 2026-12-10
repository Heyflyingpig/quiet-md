"""Markdown files opened from outside (the Finder's Open With, a double-click, the command line)
open in a tab of the window in front, not a window of their own (group report, 2026-12-10).

In one scratch library, played three times: with the app running, two files handed over as the
system hands them (`openfile`) each get a tab, the text taking the keyboard, and one handed over
again brings its tab forward, no new tab or window; started with a file on the command line, the
window comes back with its tabs and the file in one more; started with a file already in a tab,
that tab comes forward.

Build with --features devtools (any profile). FDL_BIN selects the build.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
repo = here.parent.parent
binary = os.environ.get("FDL_BIN") or str(repo / "target" / "release" / "quiet_md")
work = Path(tempfile.mkdtemp(prefix="quiet-open-in-tab-"))
lib = work / "lib"
shutil.copytree(here / "lib_clean", lib)
ext = work / "ext"
ext.mkdir()
for name in ("alpha", "beta", "gamma"):
    (ext / f"{name}.md").write_text(f"# {name.title()}\n\n{name} text\n")


def play(name, steps, *args):
    script = work / f"{name}.txt"
    script.write_text("wait 3000\n" + steps + "\nquit\n")
    env = {"HOME": os.path.expanduser("~"), "QUIET_MD_HOME": str(lib), "FDL_SCRIPT": str(script),
           "FDL_SHOTS": str(work), "PATH": "/opt/homebrew/bin:/usr/bin:/bin"}
    log = work / f"{name}.log"
    code = subprocess.run([binary, *args], env=env, cwd=work, stdout=open(log, "w"), stderr=subprocess.STDOUT).returncode
    text = log.read_text(errors="replace")
    tabs = [l for l in text.splitlines() if l.startswith("devtools: tabs")]
    if code or any("typing false" in l for l in tabs):
        sys.exit(f"{name}: exit {code}, {tabs}; see {log}")
    print(f"ok  {name}: {'; '.join(tabs)}")


a, b, g = (ext / f"{n}.md" for n in ("alpha", "beta", "gamma"))
play("running", f"openfile {a}\nwait 1500\ntabs 2\nshowing alpha\nopenfile {b}\nwait 1500\ntabs 3\nshowing beta\n"
     f"openfile {a}\nwait 1500\ntabs 3\nshowing alpha\nwindows 1\nwait 1000")
play("started-with-a-new-file", "wait 1000\ntabs 4\nshowing gamma\nwindows 1", str(g))
play("started-with-one-open", "wait 1000\ntabs 4\nshowing beta\nwindows 1", str(b))
print(f"all passed ({work})")
