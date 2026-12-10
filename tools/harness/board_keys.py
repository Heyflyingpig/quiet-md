"""The 画板's shortcuts and details of board-parity block P1 (docs/design/board-parity.md),
in a disposable library, read back from `board-state` log lines and screenshots:

- ⇧2 zooms to the selection inside the viewport, ⇧3 fits it (a larger zoom for a small shape);
  PgDn / ⇧PgDn move the page down / right.
- A with the arrow tool cycles sharp → round → elbow; X is the pen; Q locks the tool and,
  unlocked, goes back to the selection tool; V is the selection tool.
- In the line editor ⌘D duplicates the selected point, and Delete selects the point before it;
  the right-click menu there has no 编辑线条.
- ⌘D on a shape makes one more; ⌥H distributes three shapes.
- A right drag pans with no menu; a right click with no drag opens it; the middle button pans.
- ⌘⌥C (copy styles) shows a toast; the pen's Pressure row shows.
- The arrowhead picker takes letters, arrow keys and Enter.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_KEYS_OUT).
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(os.environ.get("BOARD_KEYS_OUT") or tempfile.mkdtemp(prefix="quiet-board-keys-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`); the sidebar is closed first.
STEPS = """
key r
drag 400 300 480 360
key escape
board-state rect
key shift-2
wait 400
board-state zoom2
key shift-3
wait 400
board-state zoom3
key shift-1
wait 400
board-state fit
key pagedown
board-state pgdn
key shift-pagedown
board-state shift-pgdn
key pageup
key shift-pageup
board-state back
key a
board-state arrow
key a
board-state arrow-a
key a
board-state arrow-aa
key a
board-state arrow-aaa
key x
wait 200
shot pen-panel
board-state pen
key q
board-state locked
key q
board-state unlocked
key r
key v
board-state v
key l
drag 300 500 500 500
key escape
click 400 500
board-state line
key enter
wait 200
click 500 500
board-state line-point
key cmd-d
wait 200
board-state line-dup
key backspace
wait 200
board-state line-del
rclick 400 500
wait 300
shot line-menu
board-state line-menu
key escape
key escape
key escape
click 900 650
key cmd-a
key backspace
key r
drag 300 200 360 260
key r
drag 420 200 480 260
key r
drag 600 200 660 260
key escape
key cmd-a
board-state three
key alt-h
wait 200
shot distributed
key escape
click 300 230
key cmd-d
wait 200
board-state dup
key cmd-alt-c
wait 300
shot copy-styles
board-state pan-before
rdown 800 600
rdragto 760 580
rdragto 700 560
rup 700 560
wait 300
board-state pan-right
rclick 800 600
wait 300
board-state rclick
shot rclick-menu
key escape
mdown 800 600
mdragto 760 600
mdragto 700 600
mup 700 600
wait 200
board-state pan-middle
key cmd-a
key backspace
key a
drag 500 450 800 450
wait 300
shot arrow-panel
click 150 471
wait 300
key e
board-state head-e
key right
board-state head-right
key a
wait 200
shot head-picker
board-state head-a
key enter
wait 200
key e
board-state head-closed
"""


def script():
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    # a step at a time, a frame drawn between (as board_text_inplace.py does)
    s += "".join(f"{l}\nwait 120\n" for l in STEPS.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        d = dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2]))
        out[m[1]] = d
    return out


def main():
    lib = work / "source"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
    (work / "script.txt").write_text(script())
    out = work / "run"
    subprocess.run([sys.executable, str(here / "run.py"), str(work / "script.txt"), str(lib), str(out)], check=True, timeout=300)
    s = states((out / "log").read_text(errors="replace"))
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    f = lambda k, f: float(s[k][f].split(",")[0])
    check("⇧2 keeps 100% for a small shape (zoomToFitSelectionInViewport)", f("zoom2", "zoom") <= 1.0)
    check("⇧3 zooms in to fit it", f("zoom3", "zoom") > f("zoom2", "zoom"))
    check("PgDn moves the page", s["pgdn"]["scroll"] != s["fit"]["scroll"])
    check("⇧PgDn moves it sideways", s["shift-pgdn"]["scroll"].split(",")[0] != s["pgdn"]["scroll"].split(",")[0])
    check("PgUp / ⇧PgUp bring it back", s["back"]["scroll"] == s["fit"]["scroll"])
    check("A: the arrow tool", s["arrow"]["tool"] == "Arrow")
    types = [s[k]["arrow"] for k in ("arrow", "arrow-a", "arrow-aa", "arrow-aaa")]
    check(f"A again cycles the arrow type {types}", types[1] != types[0] and types[2] not in types[:2] and types[3] == types[0])
    check("X: the pen", s["pen"]["tool"] == "FreeDraw")
    check("Q locks the tool", s["locked"]["locked"] == "true")
    check("Q unlocks it and goes back to the selection tool", s["unlocked"]["locked"] == "false" and s["unlocked"]["tool"] == "Selection")
    check("V: the selection tool", s["v"]["tool"] == "Selection")
    check("a line selected", s["line"]["selected"].startswith("[Line/2"))
    check("its end point selected in the editor", s["line-point"]["editing"] == "[1]")
    check("⌘D duplicates the point", s["line-dup"]["selected"].startswith("[Line/3"))
    check("Delete selects the point before", s["line-del"]["selected"].startswith("[Line/2") and s["line-del"]["editing"] not in ("-", "[]"))
    check("the line editor's right-click menu opens", s["line-menu"]["menu"] == "true")
    check("three shapes", s["three"]["elements"] == "3")
    check("⌘D makes one more", s["dup"]["elements"] == "4")
    check("a right drag pans", s["pan-right"]["scroll"] != s["pan-before"]["scroll"])
    check("… and opens no menu", s["pan-right"]["menu"] == "false")
    check("a right click opens it", s["rclick"]["menu"] == "true")
    check("the middle button pans", s["pan-middle"]["scroll"] != s["rclick"]["scroll"])
    head = lambda k: s[k]["selected"].split("/")[2]
    check("the picker: E picks the triangle", head("head-e") == "Some(Triangle)")
    check("→ the next one", head("head-right") == "Some(TriangleOutline)")
    check("A a hidden one (More options opens)", head("head-a") == "Some(Circle)" and s["head-a"]["tool"] == "Selection")
    check("Enter closes it: E is the eraser again", s["head-closed"]["tool"] == "Eraser")
    print(out, "— look at line-menu (no 编辑线条 / Edit line), distributed, copy-styles (toast), rclick-menu, pen-panel (Pressure), head-picker")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
