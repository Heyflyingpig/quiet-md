"""The 画板's element links, board-parity block P6 (docs/design/board-parity.md), in a disposable
library, read back from `board-state` log lines and screenshots:

- ⌘K on a selected shape opens the link popup's field; a link typed and ↩ is set, and the popup
  shows it (only shown: no external link is clicked). The icon shows at the shape's top right
  once it isn't selected, and hovering it gives the pointer and the tooltip.
- The right-click menu has 添加链接 and 复制此对象的链接; the latter puts a `quietmd://` link
  to the shape on the clipboard (the simulated one).
- 删除 in the popup removes the link; the panel's 链接 button opens the field too.
- 链接到对象 in the popup: the dialog, a click on another shape puts that shape's link in its
  field, 确定 sets it. The icon of a link to an element shows its tooltip (前往目标元素) and,
  clicked, goes there: the target is selected.
- The copied link handed to the app as `quiet open` does (`url`), scrolled away first: the board
  file opens again on the target, selected.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_LINKS_OUT).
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
work = Path(os.environ.get("BOARD_LINKS_OUT") or tempfile.mkdtemp(prefix="quiet-board-links-"))
work.mkdir(parents=True, exist_ok=True)
CLIP = work / "copied-link.txt"

# Board coordinates (`origin board`); shape A at 300,300–400,380, B at 700,500–800,580: A's
# icon is at (408, 292).
FULL = f"""
clip clear
key r
drag 300 300 400 380
key r
drag 700 500 800 580
key escape
click 300 340
board-state picked-a
key cmd-k
board-state editing
type https://example.com/docs
key enter
board-state ext
shot popup-info
key escape
move 600 680
wait 200
shot icon
move 407 291
move 408 292
wait 1500
board-state hover-ext
shot tooltip-ext
move 600 680
click 300 340
anchor board-link-remove
board-state removed
click 700 540
wait 300
shot panel
board-state picked-b
anchor board-act-link
board-state panel-edit
type notes
key escape
board-state panel-saved
rclick 700 540
wait 200
shot menu
row Copy link to object
clip save {CLIP}
board-state copied
click 600 680
click 300 340
key cmd-k
type x
key enter
anchor board-link-edit
board-state edit-again
key escape
anchor board-link-to-element
board-state dialog-open
click 700 540
wait 200
board-state dialog-picked
shot dialog
anchor board-element-link-confirm
board-state linked
move 600 680
move 407 291
move 408 292
wait 1500
board-state hover-el
shot tooltip-element
click 408 292
wait 300
board-state jumped
shot jumped
wheel 500 400 -2000
key escape
key escape
wait 800
url @{CLIP}
wait 1500
board-state via-url
shot via-url
"""

# The dark look: the popup, the icons, the dialog.
DARK = """
key r
drag 300 300 400 380
key r
drag 700 500 800 580
key escape
click 300 340
key cmd-k
type https://example.com/docs
key enter
shot popup-info
key escape
click 700 540
key cmd-k
shot popup-editor
key escape
key escape
move 600 680
wait 200
shot icon
click 700 540
rclick 700 540
wait 200
shot menu
key escape
click 300 340
anchor board-link-to-element
click 700 540
wait 200
shot dialog
anchor board-element-link-confirm
move 600 680
wait 200
shot icons
"""


def script(steps):
    s = "resize 1100 1000\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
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
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"script-{name}.txt"), str(lib), str(out)], check=True, timeout=300)
    return out, states((out / "log").read_text(errors="replace"))


def main():
    out, s = run("light", "light", FULL)
    dark, _ = run("dark", "dark", DARK)
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    ids = lambda k: s[k]["link_sel"].strip("[]").split()
    links = lambda k: dict(l.split(">", 1) for l in s[k]["links"].strip("[]").split())
    a = ids("picked-a")[0]
    check("⌘K opens the field on the selected shape", s["editing"]["link_popup"] == f"{a}:Editor")
    check("↩ sets the link and the popup shows it", links("ext").get(a) == "https://example.com/docs" and s["ext"]["link_popup"] == f"{a}:Info")
    check("hovering the icon: the pointer, the link hovered (not opened)", s["hover-ext"]["link_hover"] == a and s["hover-ext"]["cursor"] == "PointingHand" and s["hover-ext"]["link_opened"] == "-")
    check("删除 removes it", a not in links("removed") and s["removed"]["link_popup"] == "-")
    b = ids("panel-edit")[0]
    check("the panel's 链接 opens the field", s["panel-edit"]["link_popup"] == f"{b}:Editor")
    check("Esc in the field saves it", links("panel-saved").get(b) == "notes")
    copied = CLIP.read_text().strip() if CLIP.exists() else ""
    check(f"复制此对象的链接 copies a link to it ({copied})", copied.startswith("quietmd://open?doc=") and copied.endswith(f"&element={b}") and "block=" not in copied)
    check("the popup's 编辑 opens the field again", s["edit-again"]["link_popup"] == f"{a}:Editor")
    check("链接到对象 opens the dialog, the selection cleared", s["dialog-open"]["link_dialog"] == a and s["dialog-open"]["link_sel"] == "[]")
    check("a click on B puts B's link in the field", s["dialog-picked"]["link_field"] == copied)
    check("确定 sets it on A", links("linked").get(a) == copied and s["linked"]["link_dialog"] == "-")
    check("the icon's hover", s["hover-el"]["link_hover"] == a)
    check("clicking the icon goes to B, selected", ids("jumped") == [b] and s["jumped"]["link_opened"] == copied)
    check("the link handed over after leaving the board opens it on B", ids("via-url") == [b])
    print(out, "— look at popup-info, icon, tooltip-ext, menu, dialog, tooltip-element, jumped, via-url")
    print(dark, "— the dark look: popup-info, popup-editor, icon, menu, dialog, icons")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
