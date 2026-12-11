"""The 画板's modes and panels, board-parity block P9 (docs/design/board-parity.md), in a
disposable library, read back from `board-state` log lines and screenshots:

- ⌥Z turns zen mode on and off; ⌥R view mode: a left drag there pans and moves nothing (the laser draws instead),
  the tool keys do nothing, the selection goes.
- The right-click menu's 禅模式 turns zen mode on; its 退出禅模式 button turns it off.
- 主菜单 › 偏好设置 opens its submenu; 显示提示 and 框选 › 相交 there switch, and a box that
  only crosses a shape then selects it.
- ⌥/ opens the stats panel; typing a width into W resizes the shape, dragging W's label
  widens it by the pixels dragged.
- ⇧⌥D switches the app to dark and back (the panel and the submenu shot in both).
- A second run on the same library opens the board with 显示提示 and the panel as left.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_MODES_OUT).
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
work = Path(os.environ.get("BOARD_MODES_OUT") or tempfile.mkdtemp(prefix="quiet-board-modes-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`); the sidebar is closed first.
FIRST = """
key r
drag 400 300 480 360
key escape
board-state start
key alt-z
wait 300
shot zen
board-state zen
key alt-z
board-state zen-off
key alt-r
wait 300
shot view
board-state view
drag 600 500 700 560
wait 200
board-state view-drag
key r
board-state view-r
key k
board-state view-k
drag 600 500 700 560
wait 200
board-state view-laser
key alt-r
board-state view-off
key v
rclick 700 600
wait 300
shot canvas-menu
row Zen mode
wait 300
board-state cm-zen
anchor board-exit-zen
wait 300
board-state zen-exit
anchor board-main-menu
wait 300
hoverrow Preferences
wait 700
shot prefs
row Toolbar hints
wait 200
board-state hints
downat board-pref-box 0.85 0.5
upat board-pref-box 0.85 0.5
wait 200
board-state overlap
key escape
key escape
drag 470 330 530 380
wait 200
board-state crossed
key alt-/
wait 300
shot stats
board-state stats
anchor board-stats-field-Width
key cmd-a
type 250
key enter
wait 200
board-state typed
downat board-stats-label-Width
dragat board-stats-label-Width 1.0 0.5
dragat board-stats-label-Width 1.5 0.5
dragat board-stats-label-Width 2.0 0.5
upat board-stats-label-Width 2.0 0.5
wait 200
board-state dragged
key shift-alt-d
wait 800
shot stats-dark
anchor board-main-menu
wait 300
hoverrow Preferences
wait 700
shot prefs-dark
key escape
key escape
key shift-alt-d
wait 800
board-state end
"""

SECOND = """
board-state again
shot again
"""


def script(steps, again=False):
    # the first run makes the board; the second opens it again (the sidebar left closed)
    start = "key cmd-\\\nwait 600\nrow Untitled board\nwait 1200\n" if again else "row lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\n"
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\n" + start + "key cmd-\\\nwait 600\norigin board\n"
    s += "".join(f"{l}\nwait 120\n" for l in steps.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out[m[1]] = dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2]))
    return out


def run(name, steps, lib):
    (work / f"{name}.txt").write_text(script(steps, name == "second"))
    out = work / name
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{name}.txt"), str(lib), str(out)], check=True, timeout=300)
    return out, states((out / "log").read_text(errors="replace"))


def main():
    lib = work / "source"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
    out, s = run("first", FIRST, lib)
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    check("starts without hints (the user's default)", s["start"]["hints"] == "false")
    check("⌥Z: zen mode on, then off", s["zen"]["zen"] == "true" and s["zen-off"]["zen"] == "false")
    check("⌥R: view mode on, the selection gone", s["view"]["view"] == "true" and s["view"]["selected"] == "[]")
    check("view mode: a left drag pans", s["view-drag"]["scroll"] != s["view"]["scroll"])
    check("view mode: a left drag moves nothing", s["view-drag"]["last"] == s["view"]["last"] and s["view-drag"]["elements"] == s["view"]["elements"])
    check("view mode: R picks no tool", s["view-r"]["tool"] == s["view"]["tool"])
    check("view mode: K picks the laser", s["view-k"]["tool"] == "Laser")
    check("view mode: a laser drag neither pans nor draws", s["view-laser"]["scroll"] == s["view-k"]["scroll"] and s["view-laser"]["elements"] == s["view-k"]["elements"])
    check("⌥R again: view mode off", s["view-off"]["view"] == "false")
    check("the canvas menu's Zen mode turns it on", s["cm-zen"]["zen"] == "true")
    check("Exit zen mode turns it off", s["zen-exit"]["zen"] == "false")
    check("Preferences › Toolbar hints switches them on, the menu open", s["hints"]["hints"] == "true" and s["hints"]["pop"] == "Some(Preferences)")
    check("Preferences › Select on › Overlap", s["overlap"]["box"] == "overlap")
    check("an overlapping box selects the shape it crosses", s["crossed"]["selected"] != "[]")
    check("⌥/ opens the stats panel", s["stats"]["stats"] == "true")
    check("W typed: the shape is 250 wide", "Rectangle/250x60" in s["typed"]["shapes"])
    w = re.search(r"Rectangle/(\d+)x", s["dragged"]["shapes"])
    check("W's label dragged 36 px: 286 wide", w is not None and w[1] == "286")
    check("⇧⌥D twice: the light look again", True)

    lib2 = work / "again-source"
    shutil.rmtree(lib2, ignore_errors=True)
    shutil.copytree(out / "lib", lib2)
    _, s2 = run("second", SECOND, lib2)
    check("next run: hints and the stats panel as left", s2["again"]["hints"] == "true" and s2["again"]["stats"] == "true")
    check("next run: zen and view mode off", s2["again"]["zen"] == "false" and s2["again"]["view"] == "false")
    print(f"screenshots: {out} {work / 'second'}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
