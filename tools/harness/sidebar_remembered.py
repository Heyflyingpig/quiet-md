"""The sidebar stays as it was left (#510): hidden with ⌘\\, it is hidden in the next main window too.

First run: the sidebar is open (`frame` logs `sidebar true`), ⌘\\ hides it, quit. Second run on that run's
library (its preferences): the window opens with the sidebar hidden; ⌘\\ shows it again, and a third run
opens it shown. Build with --release --features devtools, then run this file. Only scratch libraries are
used.
"""
from pathlib import Path
import re
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-sidebar-kept-")
source = work / "source"
(source / "Inbox").mkdir(parents=True)
(source / "Inbox" / "Start.xml").write_text("<title>Start</title>\n<p>x</p>\n")


def run(name, src, steps):
    script = work / f"{name}.txt"
    script.write_text("resize 1100 800\nwait 1500\nframe\n" + steps + "wait 500\nquit\n")
    out = work / name
    assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(src), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
    return re.findall(r"devtools: frame \S+ \S+ sidebar (true|false)", (out / "log").read_text(errors="replace")), out


frames, first = run("first", source, "key cmd-\\\nwait 400\nframe\n")
assert frames == ["true", "false"], f"the first window opens with the sidebar and ⌘\\ hides it: {frames}; see {first}"
frames, second = run("second", first / "lib", "key cmd-\\\nwait 400\nframe\n")
assert frames == ["false", "true"], f"the next window should open with the sidebar hidden: {frames}; see {second}"
frames, third = run("third", second / "lib", "")
assert frames == ["true"], f"shown again, it stays shown: {frames}; see {third}"
print(f"sidebar: hidden or shown by hand, the next window opens as it was left ({work})")
