"""The mouse's back / forward side buttons drive 后退 / 前进 (scratch library).

Opens Alpha, then Bravo: the side button "back" shows Alpha again and "forward"
Bravo. Going back and opening a new page (Charlie) drops what was ahead, as in a
browser: "forward" then changes nothing. With the search or 移动到 dialog open,
neither the buttons nor ⌘[ change the page behind it; with a row's menu open,
the press closes the menu and only the next one goes back. A board opened after Alpha still lets
the buttons walk back to it — they act on the document history the way the 前往
menu and Alt+←/→ do, leaving the board's own ⌘[ / ⌘] to their block moves.

The buttons are fed as `MouseButton::Navigate(..)` mouse-down events, as GPUI
translates a real side button on every platform. Build with
`--features devtools`. FDL_BIN selects another build.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-nav-buttons-")
W, H = 1200, 850

A, B, C = ("aaaaaaaa-0000-0000-0000-000000000001",
           "aaaaaaaa-0000-0000-0000-000000000002",
           "aaaaaaaa-0000-0000-0000-000000000003")

source = work / "source"
(source / "docs").mkdir(parents=True)
(source / "index.json").write_text(json.dumps({
    A: {"created": 1, "modified": 1, "opened": 1},
    B: {"created": 2, "modified": 2, "opened": 2},
    C: {"created": 3, "modified": 3, "opened": 3},
}))
(source / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": "light", "english": True, "seen_version": "0.1.10",
    "auto_update": False, "quick_hotkey": False, "remote_images": False,
}))
(source / "docs" / (A + ".xml")).write_text("<title>Alpha</title>\n<p>BODY ALPHA</p>\n")
(source / "docs" / (B + ".xml")).write_text("<title>Bravo</title>\n<p>BODY BRAVO</p>\n")
(source / "docs" / (C + ".xml")).write_text("<title>Charlie</title>\n<p>BODY CHARLIE</p>\n")

steps = f"""resize {W} {H}
wait 1500
move 1150 820
# Alpha, then Bravo: two stops on the way back
row Alpha
wait 700
showing Alpha
row Bravo
wait 700
showing Bravo
# the side buttons walk the history like ⌘[ / ⌘]
nav back
wait 500
showing Alpha
nav forward
wait 500
showing Bravo
# back to Alpha, then a new page drops what was ahead (Bravo)
nav back
wait 500
showing Alpha
row Charlie
wait 700
showing Charlie
nav forward
wait 500
showing Charlie
# and back down the new path, forward up it again
nav back
wait 500
showing Alpha
nav forward
wait 500
showing Charlie
# a dialog over the page: neither the buttons nor ⌘[ change the page behind it
# (⌘J: the keys still reach the window after the buttons changed the page)
key cmd-j
wait 600
nav back
wait 400
key cmd-[
wait 400
key escape
wait 500
showing Charlie
rrow Alpha
wait 500
row Move to
wait 600
nav back
wait 400
key cmd-[
wait 400
click 20 830
wait 500
showing Charlie
# a menu holding the keys: the press closes it, the next one goes back
rrow Bravo
wait 500
nav back
wait 500
showing Charlie
nav back
wait 500
showing Alpha
nav forward
wait 500
showing Charlie
# a board opened after Alpha: "back" still returns to Alpha
row Alpha
wait 700
showing Alpha
row lib
wait 800
anchor create-folder
wait 500
row Board
wait 1500
nav back
wait 800
showing Alpha
quit
"""
script = work / "steps.txt"
script.write_text(steps)
run = work / "run"
print(f"Artifacts: {work}", flush=True)
subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(run)],
               env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=120)
log = (run / "log").read_text(errors="replace")

# Nothing of this run is left running.
left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
assert str(run / "lib") not in left and str(script) not in left, f"still running: {left}"
print(f"ok: side buttons walked the history, also back from a board; see {run / 'log'}")
