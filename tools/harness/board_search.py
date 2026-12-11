"""Find on canvas and the command palette, board-parity block P10a (docs/design/board-parity.md),
in a disposable library, read back from `board-state` log lines and screenshots:

- Two texts ("apple pie", "Apple tart") and a frame; the view paged away from them. ⌘F opens the
  panel, its field takes the keys; typing "apple" finds both (none in view: no focus yet).
- ↓ focuses the first and brings it into view (the viewport moves); ↩ the next, ⇧↩ back, ↑ around
  to the last. "fra" finds the frame's default name. Esc closes the panel, the highlights go.
- ⌘/ opens the command palette; "rect" ↩ picks the rectangle tool. ⇧⌘P opens it again: the
  recent command (矩形) is current; Esc closes it. The main menu's 命令面板 and 在画布上查找 open them.
- Shot in light and dark (⇧⌥D with the panel and palette closed, as their fields keep the keys):
  the panel with matches highlighted, the palette.
- A second run: the library search (⌘J) for "tart" opens the board with the panel on "tart" and
  its match focused.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_SEARCH_OUT).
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
work = Path(os.environ.get("BOARD_SEARCH_OUT") or tempfile.mkdtemp(prefix="quiet-board-search-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`).
FIRST = """
key t
click 300 300
type apple pie
key escape
key escape
key t
click 520 420
type Apple tart
key escape
key escape
key f
drag 250 520 450 640
key escape
board-state made
key pagedown
key pagedown
key pagedown
board-state away
key cmd-f
wait 300
type apple
wait 300
board-state typed
key down
wait 300
board-state down
key enter
wait 200
board-state enter
key shift-enter
wait 200
board-state shift-enter
key up
wait 200
board-state up
shot search
key escape
key shift-alt-d
wait 800
key cmd-f
wait 400
key down
wait 300
shot search-dark
key escape
key shift-alt-d
wait 600
key cmd-f
wait 300
key cmd-a
type fra
wait 300
board-state frame
key escape
wait 200
board-state closed
key cmd-/
wait 400
board-state palette
shot palette
type rect
wait 200
board-state palette-rect
shot palette-rect
key enter
wait 300
board-state ran
key shift-alt-d
wait 800
key cmd-shift-p
wait 400
board-state recent
shot palette-dark
key escape
wait 300
board-state palette-closed
key shift-alt-d
wait 600
anchor board-main-menu
wait 300
shot menu
row Command palette
wait 400
board-state menu-palette
key escape
wait 300
anchor board-main-menu
wait 300
row Find on canvas
wait 400
board-state menu-search
key escape
wait 200
key escape
key escape
"""

SECOND = """
key cmd-j
wait 500
type tart
wait 600
key enter
wait 1500
origin board
board-state found
shot found
"""


def script(steps, again=False):
    start = "key cmd-\\\nwait 600\n" if again else "row lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\n" + start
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

    view = lambda k: (s[k]["zoom"], s[k]["scroll"])
    check("two texts and a frame made", s["made"]["elements"] == "3")
    check("⌘F, typed: two matches, none in view so no focus", s["typed"]["search"] == "[apple]" and s["typed"]["matches"] == "2" and s["typed"]["focus"] == "-1")
    check("↓: the first match focused, brought into view", s["down"]["focus"] == "0" and view("down") != view("typed"))
    check("↩: the next", s["enter"]["focus"] == "1")
    check("⇧↩: back", s["shift-enter"]["focus"] == "0")
    check("↑: around to the last", s["up"]["focus"] == "1")
    check("the frame's default name found", s["frame"]["search"] == "[fra]" and s["frame"]["matches"] == "1")
    check("Esc closes the panel", s["closed"]["search"] == "-")
    check("⌘/ opens the palette, a command current", s["palette"]["palette"] == "[]" and s["palette"]["current"] != "-")
    check("\"rect\": Rectangle first", s["palette-rect"]["current"] == "Rectangle")
    check("↩ runs it: the rectangle tool", s["ran"]["tool"] == "Rectangle" and s["ran"]["palette"] == "-")
    check("⇧⌘P: the recent command current", s["recent"]["current"] == "Rectangle")
    check("Esc closes the palette", s["palette-closed"]["palette"] == "-")
    check("main menu › Command palette", s["menu-palette"]["palette"] != "-")
    check("main menu › Find on canvas", s["menu-search"]["search"] != "-")

    lib2 = work / "again-source"
    shutil.rmtree(lib2, ignore_errors=True)
    shutil.copytree(out / "lib", lib2)
    _, s2 = run("second", SECOND, lib2)
    f = s2.get("found", {})
    check("library search › tart: the board finds it, focused", f.get("search") == "[tart]" and f.get("matches") == "1" and f.get("focus") == "0")
    print(f"screenshots: {out} {work / 'second'}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
