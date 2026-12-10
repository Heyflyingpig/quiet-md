"""The 画板's new tools, board-parity block P8a (docs/design/board-parity.md), in a disposable
library, read back from `board-state` log lines (`<label>+p8`) and screenshots:

- K picks the laser; a drag draws its trail (the overlay only): the scene, its backgrounds and
  the undo steps stay as they were, the tool stays on, and the trail is gone a little over a
  second after the release (no frames asked for after that: `laser=false trails=0`).
- B picks the bucket fill; a click inside a rectangle with no background adds a fill there in
  the fallback green (#b2f2bb, under the rectangle as upstream places it), one undo step, the tool still on; B again takes the next color
  and a click on that fill restyles it (no new element).
- I opens the eye dropper: over the green fill its preview shows that color, a click gives it to
  the selected rectangle's background and closes it (it already had it: the bucket's color is
  the shared default); ⇧S and a click give that color to its stroke; Esc cancels.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_TOOLS_NEW_OUT): the laser's
trail, the bucket's panel, the eye dropper's preview and the color picker's eye dropper button,
in the light and dark looks.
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
work = Path(os.environ.get("BOARD_TOOLS_NEW_OUT") or tempfile.mkdtemp(prefix="quiet-board-tools-new-"))
work.mkdir(parents=True, exist_ok=True)

# Board coordinates (`origin board`): rectangle A at 300,300–500,450 (no background), B at
# 650,300–800,420 once the fill is made.
FULL = """
key r
drag 300 300 500 450
key escape
click 900 700
board-state base
key k
board-state laser-on
down 200 550
bench 30 dragby 8 2
board-state laser-drawing
bench 10 dragby 8 -3
shot laser
bench 10 dragby 8 -3
up 600 600
board-state laser-fading
wait 1600
board-state laser-gone
wait 1000
board-state laser-idle
key b
board-state bucket-on
shot bucket-panel
click 400 375
wait 200
board-state filled
key b
board-state cycled
click 400 375
wait 200
board-state restyled
key v
key r
drag 650 300 800 420
board-state b-made
key i
move 380 360
wait 300
board-state dropping
shot dropper
click 380 360
wait 300
board-state picked
key shift-s
board-state stroke-dropper
click 380 360
wait 300
board-state stroke-picked
key shift-s
board-state stroke-again
key escape
board-state cancelled
key s
wait 300
shot picker
"""

# The dark look: the same shots.
DARK = """
key r
drag 300 300 500 450
key escape
click 900 700
key k
down 200 550
bench 40 dragby 8 2
shot laser
up 520 630
wait 1800
key b
shot bucket-panel
click 400 375
wait 200
key v
key r
drag 650 300 800 420
key i
move 380 360
wait 300
board-state dropping
shot dropper
key escape
key s
wait 300
shot picker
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
    # frames drawn during the waits as the display link would (the trail's animation)
    os.environ["FDL_ANIMATE"] = "1"
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"script-{name}.txt"), str(lib), str(out)], check=True, timeout=300)
    return out, states((out / "log").read_text(errors="replace"))


def near(hex_a, hex_b, tol=4):
    a, b = hex_a.lstrip("#"), hex_b.lstrip("#")
    if len(a) < 6 or len(b) < 6: return False
    return all(abs(int(a[i:i + 2], 16) - int(b[i:i + 2], 16)) <= tol for i in (0, 2, 4))


def main():
    out, s = run("light", "light", FULL)
    dark, d = run("dark", "dark", DARK)
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    p = lambda k: s.get(k + "+p8", {})
    bgs = lambda k: p(k).get("bgs", "[]").strip("[]").split()
    check("K picks the laser", s["laser-on"]["tool"] == "Laser")
    check("dragging draws a trail", p("laser-drawing").get("laser") == "true" and int(p("laser-drawing").get("trails", "0")) >= 1)
    same = lambda k: s[k]["elements"] == s["base"]["elements"] and bgs(k) == bgs("base") and p(k)["undo"] == p("base")["undo"]
    check("the trail leaves the scene and the history alone", same("laser-drawing") and same("laser-gone"))
    check("still fading just after the release", p("laser-fading").get("laser") == "true")
    check("gone 2 s after: no trail, no frames asked for", p("laser-gone").get("laser") == "false" and p("laser-gone").get("trails") == "0" and s["laser-gone"]["tool"] == "Laser")
    check("idle afterwards: no frame asked for in the next second (frames drawn anyway)", p("laser-idle").get("laser_frames") == p("laser-gone").get("laser_frames"))
    check("B picks the bucket fill", s["bucket-on"]["tool"] == "BucketFill")
    n0 = int(s["base"]["elements"])
    check("a click inside the rectangle adds a green fill, one undo step, the tool still on",
          int(s["filled"]["elements"]) == n0 + 1 and any(b.startswith("Line/#b2f2bb") for b in bgs("filled")) and int(p("filled")["undo"]) == int(p("base")["undo"]) + 1
          and s["filled"]["tool"] == "BucketFill" and s["filled"]["selected"] == "[]")
    cycled = p("cycled").get("cur_bg", "")
    check(f"B again takes the next color ({cycled})", cycled not in ("", "transparent", "#b2f2bb"))
    check("a click on the fill restyles it", int(s["restyled"]["elements"]) == n0 + 1 and any(b.startswith(f"Line/{cycled}") for b in bgs("restyled")))
    shown = p("dropping").get("dropper", "-")
    check(f"I opens the eye dropper, showing the fill's color ({shown})", shown.startswith("Some(false)/") and near(shown.split("/")[1], cycled))
    picked = bgs("picked")[-1] if bgs("picked") else ""
    check(f"a click gives it to the selected rectangle ({picked}) and closes it",
          picked.startswith("Rectangle/") and near(picked.split("/")[1], cycled) and p("picked").get("dropper") == "-")
    check("⇧S opens it for the stroke", p("stroke-dropper").get("dropper", "-").startswith("Some(true)/"))
    sp = bgs("stroke-picked")[-1].split("/") if bgs("stroke-picked") else ["", "", "", ""]
    check(f"its click gives the fill's color to the rectangle's stroke ({sp[-1]}), the background kept", sp[0] == "Rectangle" and near(sp[-1], cycled) and near(sp[1], cycled) and bgs("b-made")[-1].split("/")[-1] == "#1e1e1e")
    check("Esc cancels it", p("cancelled").get("dropper") == "-")
    dshown = d.get("dropping+p8", {}).get("dropper", "-")
    check(f"dark: the preview's pick is the light color again ({dshown})", dshown.startswith("Some(false)/") and near(dshown.split("/")[1], "#b2f2bb", 6))
    print(out, "— look at laser, bucket-panel, dropper, picker")
    print(dark, "— the dark look: laser, bucket-panel, dropper, picker")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
