"""The board's local library, board-parity block P10b (docs/design/board-parity.md), in a
disposable library (its file, `board-library.excalidrawlib`, lands in the run's own settings
folder: `QUIET_MD_HOME`), read back from `board-state` log lines, the files and screenshots:

- A rectangle drawn (selected). The top-right trigger opens the library tab: empty, the selection
  shown first with its +. Right-click › Add to library: one item, the file written (v2).
- A click on the item inserts it at the view's center: one element more, the copy selected.
- The … menu › Export with a picked path: a v2 file with the item. › Reset library, confirmed:
  none left. › Load the exported file: one again. A `.excalidrawlib` dropped on the canvas (the v1
  fixture) adds its item: two.
- ⇧-click selects an item; Esc in the panel clears the selection, the panel stays; Esc again closes
  it. ⌘F while the library is open (its field not focused) goes to find (one sidebar tab at a time), the trigger shuts it.
- An item dragged out onto the canvas goes in where it falls.
- The command palette's 素材库 toggles it (open there, so it shuts); 添加到素材库 adds the selection.
- Shot in light and dark (the panel with thumbnails, the … menu, the confirmation).

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_LIBRARY_OUT).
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
repo = here.parent.parent
work = Path(os.environ.get("BOARD_LIBRARY_OUT") or tempfile.mkdtemp(prefix="quiet-board-library-"))
work.mkdir(parents=True, exist_ok=True)
exported = work / "exported.excalidrawlib"
fixture = repo / "crates/core/tests/fixtures/fixture_library.excalidrawlib"

# Board coordinates (`origin board`).
STEPS = f"""
key r
drag 400 300 520 380
board-state made
anchor board-library-trigger
wait 600
board-state opened
shot pending
rclick 460 340
wait 300
row Add to library
wait 900
board-state added
shot added
anchor board-lib-item-0
wait 400
board-state inserted
pick {exported}
anchor board-library-menu
wait 300
shot menu
row Export
wait 600
anchor board-library-menu
wait 300
row Reset library
wait 400
shot confirm
anchor board-lib-remove-confirm
wait 400
board-state reset
pick {exported}
anchor board-library-menu
wait 300
row Load
wait 800
board-state loaded
filedrag 700 550 {fixture}
wait 200
filedrop 700 550
wait 900
board-state dropped
shot two
mods shift
anchor board-lib-item-0
mods none
wait 300
board-state shift
key escape
wait 300
board-state esc1
key escape
wait 300
board-state esc2
anchor board-library-trigger
wait 600
click 300 650
wait 300
key cmd-f
wait 400
board-state to-find
anchor board-library-trigger
wait 400
board-state trigger-shut
anchor board-library-trigger
wait 800
board-state before-drag
downat board-lib-item-1
dragto 600 500
dragto 500 580
up 500 580
wait 600
board-state dragged
click 300 650
wait 300
key shift-alt-d
wait 1500
shot dark
key shift-alt-d
wait 600
board-state palette-before
key cmd-/
wait 400
shot palette
type library
wait 300
board-state palette-typed
key enter
wait 600
board-state palette-ran
click 300 650
key cmd-a
wait 200
key cmd-/
wait 400
shot palette-2
type add to libr
wait 300
key enter
wait 900
board-state palette-added
"""


def script(steps):
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    s += "".join(f"{l}\nwait 120\n" for l in steps.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out[m[1]] = dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2]))
    return out


def main():
    lib = work / "source"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
    (work / "steps.txt").write_text(script(STEPS))
    out = work / "run"
    subprocess.run([sys.executable, str(here / "run.py"), str(work / "steps.txt"), str(lib), str(out)], check=True, timeout=400)
    s = states((out / "log").read_text(errors="replace"))
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    g = lambda k, f: s.get(k, {}).get(f)
    check("a rectangle drawn", g("made", "elements") == "1")
    check("the trigger opens the library tab, empty", g("opened", "library") == "[]" and g("opened", "lib_items") == "0")
    check("right-click › Add to library: one item", g("added", "lib_items") == "1")
    files = list(out.rglob("board-library.excalidrawlib"))
    check("the library file is in the run's own settings folder", len(files) == 1 and str(out) in str(files[0]))
    check("a click on the item inserts it", g("inserted", "elements") == "2")
    ok = exported.exists() and json.loads(exported.read_text()).get("version") == 2 and len(json.loads(exported.read_text())["libraryItems"]) == 1
    check("… › Export writes a v2 file with the item", ok)
    check("… › Reset library, confirmed: none left", g("reset", "lib_items") == "0")
    check("… › Load the exported file: one again", g("loaded", "lib_items") == "1")
    check("a dropped .excalidrawlib (v1) adds its item", g("dropped", "lib_items") == "2" and g("dropped", "elements") == "2")
    check("⇧-click selects an item", g("shift", "lib_selected") == "1")
    check("Esc clears the item selection, the panel stays", g("esc1", "lib_selected") == "0" and g("esc1", "library") == "[]")
    check("Esc again closes the panel", g("esc2", "library") == "-")
    check("⌘F goes to the find tab", g("to-find", "library") == "-" and g("to-find", "search") not in (None, "-"))
    check("the trigger shuts the sidebar", g("trigger-shut", "search") == "-" and g("trigger-shut", "library") == "-")
    before = int(g("before-drag", "elements") or 0)
    check("an item dragged onto the canvas goes in", int(g("dragged", "elements") or 0) == before + 1)
    check("palette › Library toggles the panel (shut here)", g("palette-before", "library") == "[]" and g("palette-typed", "current") == "Library" and g("palette-ran", "library") == "-")
    check("palette › Add to library adds the selection", int(g("palette-added", "lib_items") or 0) == int(g("palette-ran", "lib_items") or 0) + 1)
    print(f"screenshots: {out}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
