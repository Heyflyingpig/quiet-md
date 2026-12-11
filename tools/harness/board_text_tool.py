"""The 画板's text tool and the interactions around it, board-parity block P3
(docs/design/board-parity.md), in a disposable library, read back from
`board-state` log lines and screenshots, in the light and the dark theme:

- the text tool's hover: an empty rectangle's center outlines it, a label is
  boxed (text cursor), an arrow's free end gets a dot (pointer); a click at
  the center labels the rectangle;
- a press at a small rectangle's center dragged sideways makes free,
  fixed-width text instead, the rectangle left as it was;
- a click on the arrow's free end makes a text bound to that end;
- the fixed-width text's handle (pointer over it) makes it grow again;
- an alt-click cycles the selection to the element below and back;
- an alt-drag of a list item numbers the copy on and edits its text; an
  alt-drag from the text editor duplicates the edited text and edits the copy;
- in the editor ⌘] indents, ⌘⇧> grows the font, ⌘= zooms;
- the sticky note dragged out of the tool bar lands where it's dropped, edited.

Build with --release --features devtools, then run this file (FDL_BIN selects
another build). Screenshots stay in the work folder printed at the end (or
BOARD_TEXT_TOOL_OUT); it exits 1 when a check fails.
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
work = Path(os.environ.get("BOARD_TEXT_TOOL_OUT") or tempfile.mkdtemp(prefix="quiet-board-text-tool-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`); the sidebar is closed first. 100% zoom.
STEPS = """
key r
drag 300 200 500 340
key escape
key t
move 400 270
wait 200
board-state hover-container
shot hover-container
click 400 270
type Label
key escape
key escape
key t
move 400 270
wait 200
board-state hover-text
shot hover-text
key escape
key r
drag 600 200 640 240
key escape
key t
move 620 220
down 620 220
dragto 660 220
dragto 700 220
dragto 760 220
up 760 220
type Free
key escape
board-state drag-free
key escape
key a
drag 300 450 500 450
key escape
key t
move 500 450
wait 200
board-state hover-endpoint
shot hover-endpoint
click 500 450
type End
key escape
board-state endpoint
key escape
click 720 220
wait 200
move 776 232
wait 200
board-state handle-hover
shot handle
click 776 232
wait 200
board-state handle-click
key escape
click 640 230
board-state cycle0
mods alt
click 640 230
board-state cycle1
click 640 230
board-state cycle2
mods none
key escape
key t
click 300 600
type 1. foo
key escape
mods alt
down 305 600
dragto 315 640
dragto 325 660
up 325 660
mods none
wait 300
board-state list-dup
shot list-dup
type bar
board-state list-typed
key escape
key escape
key t
click 600 600
type Handed
wait 200
mods alt
down 610 600
dragto 620 640
dragto 630 680
up 630 680
mods none
wait 300
board-state handed
type Copy
board-state handed-typed
key cmd-]
board-state indent
key cmd-shift-.
wait 200
board-state bigger
key cmd-=
wait 300
board-state zoomed
key cmd-0
key escape
key escape
downat board-tool-StickyNote
dragto 860 600
dragto 880 620
dragto 900 640
wait 200
shot sticky-drag
up 900 640
wait 300
type Note
board-state sticky
shot sticky
key escape
key escape
"""


def script():
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    # a step at a time, a frame drawn between (as board_keys.py does)
    s += "".join(f"{l}\nwait 120\n" for l in STEPS.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out[m[1]] = dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2]))
    return out


def texts(st):
    """holder/auto/text/width of each text."""
    return [t.split("/") for t in st["texts"].strip("[]").split()]


def run(tag):
    lib = work / f"source-{tag}"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": tag, "english": True, "seen_version": "9.9.9"}))
    (work / f"script-{tag}.txt").write_text(script())
    out = work / tag
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"script-{tag}.txt"), str(lib), str(out)], check=True, timeout=400, env={**os.environ, "FDL_NOBLINK": "1"})
    return out, states((out / "log").read_text(errors="replace"))


def main():
    bad = []
    for tag in ("light", "dark"):
        out, s = run(tag)

        def check(what, ok):
            print(f"{'ok  ' if ok else 'FAIL'} {tag}: {what}")
            if not ok: bad.append(f"{tag}: {what}")

        def has(state, holder, text, auto=None):
            return state in s and any(t[0] == holder and t[2] == text and (auto is None or t[1] == auto) for t in texts(s[state]))

        g = lambda k, f: s.get(k, {}).get(f, "?")
        check("an empty rectangle's center: outlined", g("hover-container", "hover") == "container:Some(Rectangle)")
        check("… and a click there labels it", has("hover-text", "Rectangle", "Label"))
        check("its label: boxed, with a text cursor", g("hover-text", "hover") == "text" and g("hover-text", "cursor") == "IBeam")
        free = [t for t in texts(s["drag-free"]) if t[2] == "Free"] if "drag-free" in s else []
        check(f"a drag from a small rectangle's center: free fixed-width text {free}", len(free) == 1 and free[0][0] == "free" and free[0][1] == "false" and float(free[0][3]) >= 130)
        check("… the rectangle left as it was", "Rectangle/40x40" in g("drag-free", "shapes"))
        check("an arrow's free end: a dot and a pointer", g("hover-endpoint", "hover") == "arrow:End" and g("hover-endpoint", "cursor") == "PointingHand")
        check("… a click there binds a text to it", has("endpoint", "endpoint", "End"))
        check("the fixed-width text's handle: a pointer", g("handle-hover", "cursor") == "PointingHand")
        check("… a click on it: it grows again", has("handle-click", "free", "Free", "true"))
        sel = lambda k: g(k, "selected").strip("[]").split("/")[0]
        check(f"alt-click cycles: {sel('cycle0')} → {sel('cycle1')} → {sel('cycle2')}", sel("cycle0") == "Text" and sel("cycle1") == "Rectangle" and sel("cycle2") == "Text")
        check("alt-drag of a list item: the copy numbered on, edited", has("list-dup", "free", "2._foo") and g("list-dup", "edit") == "2._foo")
        check("… its item's text selected (typing replaces it)", g("list-typed", "edit") == "2._bar")
        check("alt-drag from the editor: the copy edited, all of it selected", g("handed", "elements") != g("list-typed", "elements") and g("handed-typed", "edit") == "Copy")
        check("… the original kept", has("handed-typed", "free", "Handed"))
        check("⌘] in the editor indents", g("indent", "edit") == "____Copy")
        check("⌘⇧> grows the font", g("bigger", "font") != g("indent", "font"))
        check("⌘= zooms", g("zoomed", "zoom") != g("bigger", "zoom") and g("zoomed", "edit") == "____Copy")
        check("the sticky note dragged out of the tool bar: dropped, edited", has("sticky", "StickyNote", "Note") and g("sticky", "tool") == "Selection")
        print(out, "— look at hover-container, hover-text, hover-endpoint, handle, list-dup, sticky-drag, sticky")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
