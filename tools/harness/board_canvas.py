"""The 画板's canvas aids, board-parity block P2 (docs/design/board-parity.md), in a disposable
library, read back from `board-state` log lines and screenshots:

- The welcome screen on a board that never had an element, gone once one is drawn.
- The grid (⌘'): screenshots at 100%, zoomed in and out (no thin lines under 50%), light and dark.
- A new shape starts at the snapped point: on the grid, and with 吸附至对象 (⌥S) on an edge
  of another shape (the snap lines show while hovering with the tool).
- Scroll bars (off by default, as on excalidraw.com; the run sets `FDL_BOARD_SCROLL_BARS=1`), a dragged scroll bar moving the view, and 滚动回到内容 when nothing is in view.
- 显示提示 off by default (no hint line, no cursor hint); ticked in the main menu's Preferences, the arrow
  tool's hint line and, with A again, the arrow type by the cursor, gone after 0.8 s.
- A click on a locked shape floats 解除锁定 over it; clicked, the shape is unlocked and selected.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_CANVAS_OUT).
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
work = Path(os.environ.get("BOARD_CANVAS_OUT") or tempfile.mkdtemp(prefix="quiet-board-canvas-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`, a 1100 × 752 board); the sidebar is closed first.
FULL = """
move 600 500
shot welcome
board-state empty
key cmd-'
shot grid-100
key shift-=
key shift-=
key shift-=
wait 200
board-state z130
shot grid-130
key shift-0
key shift--
key shift--
key shift--
key shift--
key shift--
key shift--
wait 200
board-state z40
shot grid-40
key shift-0
key r
drag 400 300 500 380
key escape
board-state a
key r
drag 603 307 703 387
key escape
board-state on-grid
key cmd-'
key alt-s
key r
move 405 450
wait 200
shot snap-lines
drag 405 450 470 520
key escape
board-state snapped
key alt-s
wheel 500 400 -3000
wheel 500 400 -3000
wait 300
board-state far
shot scroll-back
drag 1094 40 1094 300
wait 200
board-state bar-dragged
click 550 724
wait 600
board-state back
shot back
key a
move 600 500
key a
board-state hints-off
shot hints-off
key v
click 28 20
wait 300
hoverrow Preferences
wait 700
row Toolbar hints
wait 300
shot menu-hints
board-state hints-on
click 1000 650
wait 300
key a
move 610 500
wait 200
shot hint-arrow
key a
board-state cursor
shot cursor-hint
wait 1000
board-state cursor-gone
key v
click 400 300
key cmd-shift-l
click 900 600
click 400 300
wait 200
board-state locked
shot unlock-popup
click 420 232
wait 200
board-state unlocked
"""

# The dark look: what is drawn differently there.
DARK = """
move 600 500
shot welcome
key cmd-'
shot grid-100
key shift-=
key shift-=
key shift-=
wait 200
board-state z130
shot grid-130
key shift-0
key shift--
key shift--
key shift--
wait 200
shot grid-70
key shift-0
key r
drag 400 300 500 380
key escape
wheel 500 400 -500
wait 300
shot scroll-bars
"""


def script(steps):
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    # a step at a time, a frame drawn between (as board_keys.py does)
    s += "".join(f"{l}\nwait 120\n" for l in steps.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out[m[1]] = dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2]))
    return out


def run(name, look, steps):
    lib = work / f"source-{name}"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": look, "english": True, "seen_version": "9.9.9"}))
    (work / f"script-{name}.txt").write_text(script(steps))
    out = work / name
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"script-{name}.txt"), str(lib), str(out)], check=True, timeout=300, env={**os.environ, "FDL_BOARD_SCROLL_BARS": "1"})
    return out, states((out / "log").read_text(errors="replace"))


def main():
    out, s = run("light", "light", FULL)
    dark, _ = run("dark", "dark", DARK)
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    box = lambda k: [float(v) for v in s[k]["last"].split(",")]
    check(f"zoomed in and out for the grid shots ({s['z130']['zoom']}, {s['z40']['zoom']})", s["z130"]["zoom"] == "1.300" and s["z40"]["zoom"] == "0.400")
    check("an empty board: no scroll bars", s["empty"]["hbar"] == "false" and s["empty"]["vbar"] == "false")
    g = box("on-grid")
    check(f"on the grid a new shape starts on a grid point {g[:2]}", g[0] % 20 == 0 and g[1] % 20 == 0)
    a, b = box("a"), box("snapped")
    check(f"with 吸附至对象 it starts on the other's edge (x {b[0]} = {a[0]})", b[0] == a[0])
    check("scrolled away: nothing in view, a scroll bar", s["far"]["outside"] == "true" and s["far"]["vbar"] == "true")
    check("dragging the scroll bar moves the view", s["bar-dragged"]["scroll"] != s["far"]["scroll"])
    check("滚动回到内容 brings it back", s["back"]["outside"] == "false")
    check("hints are off by default: no cursor hint for A again", s["hints-off"]["hints"] == "false" and s["hints-off"]["cursor_hint"] == "-")
    check("显示提示 turns them on", s["hints-on"]["hints"] == "true")
    check(f"A again shows the arrow type by the cursor ({s['cursor']['cursor_hint']})", s["cursor"]["cursor_hint"].startswith("Arrow("))
    check("… and it goes", s["cursor-gone"]["cursor_hint"] == "-")
    check("a click on a locked shape floats the unlock button", s["locked"]["locked_id"] != "-" and s["locked"]["selected"] == "[]")
    check("clicked, the shape is unlocked and selected", s["unlocked"]["locked_id"] == "-" and s["unlocked"]["selected"].startswith("[Rectangle"))
    print(out, "— look at welcome, grid-100 / grid-130 / grid-40 (no thin lines), snap-lines, scroll-back, hints-off (no line), hint-arrow, cursor-hint, unlock-popup")
    print(dark, "— the dark look: welcome, grid-100 / grid-130 / grid-70, scroll-bars")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
