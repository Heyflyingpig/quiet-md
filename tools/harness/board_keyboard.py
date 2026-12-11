"""The board's chrome by the keyboard (docs/design/FOCUS.md, src/board/chrome/mod.rs).

Build with --release --features devtools, then run this file (FDL_BIN selects
another build). Each theme runs once against a throwaway copy of lib_clean;
screenshots land in the work folder printed at the end (or BOARD_KEYS_OUT).
`board-focus` logs the tool, the popup, the dialogs and where the keys are.

1. Tab from the canvas reaches the main menu, the lock, then the tools (one
   stop); → and → again pick Rectangle, then Diamond (keys stay on the bar).
2. The right-click menu: ↓ ↩ runs its first row and shuts it; the keys are
   the board's again, so V picks Selection.
3. Help (?): Tab stays inside it; Esc shuts it, the keys back on the board.
4. The stroke color picker (opened by the pointer) takes the keys: → picks the
   next palette color, Tab goes on to the shades then the hex field, a bad hex
   shows its error, Esc leaves the field, Esc again shuts the picker.
5. The opacity slider: ← takes it from 100 to 90.
6. Esc on a chrome control gives the keys back to the board.
7. The main menu by Tab and ↩: ↓ moves in it, Esc shuts it with the keys on
   its button, and V there still picks Selection.
8. ⌘⌫ asks to clear the canvas (the focus on Cancel: see -8-clear); Esc shuts it.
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

SCRIPT = """move 700 700
wait 1500
row lib
wait 800
anchor create-folder
wait 300
row Board
wait 1200
origin board
board-focus
key tab
key tab
key tab
wait 150
board-focus
key right
wait 150
board-focus
key right
wait 150
board-focus
shot {t}-1-tools
key escape
wait 150
board-focus
clip clear
rclick 600 400
wait 300
key down
wait 100
shot {t}-2-menu
key enter
wait 300
board-focus
key v
wait 100
board-focus
key ?
wait 400
board-focus
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
wait 150
board-focus
shot {t}-3-help
key escape
wait 300
board-focus
key r
wait 300
origin window
click 457 158
wait 400
board-focus
key right
wait 200
board-focus
shot {t}-4-picker
key tab
wait 150
board-focus
key tab
wait 150
type zz
wait 200
shot {t}-5-hex-error
key escape
wait 150
board-focus
key escape
wait 300
board-focus
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
key tab
wait 150
key left
wait 200
board-focus
shot {t}-6-opacity
key escape
wait 200
board-focus
key r
key tab
key enter
wait 300
board-focus
key down
wait 100
shot {t}-7-main-menu
key escape
wait 300
board-focus
key v
wait 100
board-focus
key cmd-delete
wait 400
shot {t}-8-clear
key escape
wait 300
board-focus
"""


def states(log):
    return [dict(kv.split("=", 1) for kv in l.split("board-focus ", 1)[1].split()) for l in log.splitlines() if "devtools: board-focus" in l]


def run(theme):
    out = work / theme
    out.mkdir(exist_ok=True)
    lib = work / f"lib-{theme}"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": theme, "english": True, "seen_version": "9.9.9"}))
    s = out / "script.txt"
    s.write_text(SCRIPT.format(t=theme))
    subprocess.run([sys.executable, str(here / "run.py"), str(s), str(lib), str(out)], check=True)
    log = (out / "log").read_text(errors="replace")
    assert "panicked" not in log, f"{theme}: panic"
    st = states(log)
    print(theme, *(" ".join(f"{k}={v}" for k, v in x.items()) for x in st), sep="\n  ")
    i = iter(st)
    nx = lambda: next(i)
    a = nx(); assert a["keys"] == "board" and a["tool"] == "Selection", a
    a = nx(); assert a["keys"].endswith("Board>Button") and a["tool"] == "Selection", a          # 1. on the tools
    a = nx(); assert a["tool"] == "Rectangle" and a["keys"].endswith("Button"), a
    a = nx(); assert a["tool"] == "Diamond" and a["keys"].endswith("Button"), a
    a = nx(); assert a["keys"] == "board", a                                                       # 6. Esc: back to the canvas
    a = nx(); assert a["menu"] == "false" and a["keys"] == "board", a                              # 2. ↓ ↩ shut the menu
    a = nx(); assert a["tool"] == "Selection", a                                                   #    V works again
    a = nx(); assert a["help"] == "true", a                                                        # 3. help
    a = nx(); assert a["help"] == "true" and "Dialog" in a["keys"], a                              #    Tab stays inside
    a = nx(); assert a["help"] == "false" and a["keys"] == "board", a                              #    Esc
    a = nx(); assert a["pop"] == "Some(Stroke)" and "ColorPicker" in a["keys"], a                  # 4. the picker has the keys
    before = a["stroke"]
    a = nx(); assert a["stroke"] != before, a                                                      #    → picked
    a = nx(); assert a["pop"] == "Some(Stroke)", a                                                 #    Tab: shades
    a = nx(); assert a["pop"] == "Some(Stroke)" and "ColorPicker" in a["keys"] and "TextField" not in a["keys"], a  # Esc left the field
    a = nx(); assert a["pop"] == "None", a                                                         #    Esc shut it
    a = nx(); assert a["opacity"] == "90", a                                                       # 5. the slider
    a = nx(); assert a["keys"] == "board", a                                                       # 6. Esc
    a = nx(); assert a["pop"] == "Some(MainMenu)" and "Menu" in a["keys"], a                       # 7. the main menu by ↩
    a = nx(); assert a["pop"] == "None" and a["keys"].endswith("Board>Button"), a                  #    Esc: back on its button
    a = nx(); assert a["tool"] == "Selection", a                                                   #    V from there
    a = nx(); assert a["pop"] == "None" and a["keys"] == "board", a                                # 8. the clear confirmation, Esc
    return out


def main():
    for theme in ("light", "dark"):
        run(theme)
    print(f"board keyboard: ok ({work})")


if __name__ == "__main__":
    main()
