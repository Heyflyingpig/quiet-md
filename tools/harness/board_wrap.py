"""W (wrap / unwrap) and Tab (switch the shape type), board-parity block P7
(docs/design/board-parity.md), in a disposable library, read back from
`board-state` / `board-focus` log lines and screenshots:

- W on a labeled rectangle frees its text (the rectangle goes); W again brings
  the same rectangle back. Unwrapped, deselected and the text picked again, W
  wraps it in a new rectangle instead.
- W on a lone ellipse wraps it in a frame; W again removes the frame.
- Tab with the ellipse selected opens the shape-switch popup (the keys stay on
  the board); Tab goes on to the next type, ⇧Tab back; a click on the popup's
  diamond switches to it; Esc closes it.
- A line goes line → sharp → curved → elbow arrow → line by Tab.
- With nothing selected Tab walks on to the chrome, as board_keyboard.py has it.

Build with --release --features devtools, then run this file (FDL_BIN selects
another build). Screenshots stay in the work folder printed at the end (or
BOARD_WRAP_OUT); it exits 1 when a check fails.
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
work = Path(os.environ.get("BOARD_WRAP_OUT") or tempfile.mkdtemp(prefix="quiet-board-wrap-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`), the sidebar closed first. The ellipse's
# popup hangs 8 left of its bottom left corner and 18 under it (100% zoom):
# its toggles (32 wide, 4 apart after 4 of padding) are rectangle, diamond,
# ellipse, so the diamond's center is 592 + 4 + 36 + 16 across.
DIAMOND = "648 338"
STEPS = """
key r
drag 300 200 480 300
key enter
type Hello
key escape
board-state labeled
key w
board-state unwrapped
key w
board-state rewrapped
shot 1-rewrapped
key w
board-state unwrapped2
key escape
click 390 250
board-state text-again
key w
board-state new-box
shot 2-new-box
key escape
key o
drag 600 200 700 300
board-state ellipse
key w
board-state framed
shot 3-framed
key w
board-state unframed
board-focus
key tab
board-focus
key tab
board-state conv-next
key shift-tab
board-state conv-back
shot 4-popup
click {DIAMOND}
board-state conv-click
board-focus
shot 5-diamond
key escape
board-focus
key l
drag 300 500 600 440
board-state line
key tab
key tab
board-state l-sharp
key tab
board-state l-curved
key tab
board-state l-elbow
shot 6-elbow
key tab
board-state l-line
key escape
board-focus
key tab
board-focus
key escape
"""


def script():
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    # a step at a time, a frame drawn between (as board_keys.py does)
    s += "".join(f"{l}\nwait 150\n" for l in STEPS.format(DIAMOND=DIAMOND).strip().split("\n"))
    return s + "quit\n"


# `board-focus` lines carry no label: theirs, in order
FOCUS = ["conv-0", "conv-open", "conv-click-focus", "conv-closed", "nothing", "walked"]


def states(log):
    kv = lambda t: dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", t))
    out = {m[1]: kv(m[2]) for m in re.finditer(r"devtools: board-state (\S+) (.*)", log)}
    out.update(zip(FOCUS, (kv(m[1]) for m in re.finditer(r"devtools: board-focus (.*)", log))))
    return out


def main():
    lib = work / "source"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
    (work / "script.txt").write_text(script())
    out = work / "run"
    subprocess.run([sys.executable, str(here / "run.py"), str(work / "script.txt"), str(lib), str(out)], check=True, timeout=300)
    log = (out / "log").read_text(errors="replace")
    s = states(log)
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    sel = lambda k: s[k]["selected"]
    n = lambda k: int(s[k]["elements"])
    check("panic-free", "panicked" not in log)
    check("a labeled rectangle", sel("labeled").startswith("[Rectangle") and n("labeled") == 2)
    check("W frees the text, the rectangle goes", sel("unwrapped").startswith("[Text") and n("unwrapped") == 1)
    check("W again brings the rectangle back", sel("rewrapped").startswith("[Rectangle") and n("rewrapped") == 2)
    check("W unwraps again", sel("unwrapped2").startswith("[Text") and n("unwrapped2") == 1)
    check("the text picked again", sel("text-again").startswith("[Text"))
    check("W then wraps it in a new rectangle", sel("new-box").startswith("[Rectangle") and n("new-box") == 2)
    check("an ellipse", sel("ellipse").startswith("[Ellipse"))
    check("W wraps it in a frame", sel("framed").startswith("[Frame") and n("framed") == 4)
    check("W again removes the frame", sel("unframed").startswith("[Ellipse") and n("unframed") == 3)
    check("no popup yet", s["conv-0"]["convert"] == "false")
    check("Tab opens the popup, the keys on the board", s["conv-open"]["convert"] == "true" and s["conv-open"]["keys"] == "board")
    check("Tab: ellipse → rectangle", sel("conv-next").startswith("[Rectangle"))
    check("⇧Tab: back to the ellipse", sel("conv-back").startswith("[Ellipse"))
    check("a click on the diamond", sel("conv-click").startswith("[Diamond") and s["conv-click-focus"]["convert"] == "true")
    check("Esc closes it", s["conv-closed"]["convert"] == "false")
    check("a line", sel("line").startswith("[Line/2/None/false/"))
    check("Tab: sharp arrow", sel("l-sharp").startswith("[Arrow") and sel("l-sharp").endswith("/sharp]"))
    check("Tab: curved arrow", sel("l-curved").startswith("[Arrow") and sel("l-curved").endswith("/round]"))
    check("Tab: elbow arrow", sel("l-elbow").startswith("[Arrow") and sel("l-elbow").endswith("/elbow]"))
    check("Tab: the line again, as it was", sel("l-line") == sel("line"))
    check("nothing selected, no popup", s["nothing"]["convert"] == "false" and s["nothing"]["keys"] == "board")
    check("Tab walks on to the chrome", s["walked"]["keys"].endswith("Button") and s["walked"]["convert"] == "false")
    print(f"board wrap: {'ok' if not bad else 'FAILED'} ({out})")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
