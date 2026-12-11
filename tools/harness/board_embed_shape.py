"""The 画板's web embeds and draw-to-shape tool, board-parity block P8b
(docs/design/board-parity.md), in a disposable library, read back from `board-state` log lines
and screenshots:

- A YouTube link pasted (the simulated clipboard) becomes a web embed at the pointer, 560 × 315,
  selected, drawn as a card (no page loads; nothing is clicked on it, so nothing opens).
- A link that can't embed (a plain page) pastes as text, as upstream's.
- ⇧X picks 画出形状; a rough rectangle drawn with it becomes a rectangle, not selected, the tool
  still on; a rough circle becomes an ellipse.
- The 更多工具 menu lists 嵌入网页 and 画出形状 (⇧X). 嵌入网页 picked from it, an embed dragged
  out opens the link field; a link that can't embed is set all the same and the embed keeps
  upstream's gray placeholder with its link.
- The same in the dark look.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_EMBED_OUT).
"""
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(os.environ.get("BOARD_EMBED_OUT") or tempfile.mkdtemp(prefix="quiet-board-embed-"))
work.mkdir(parents=True, exist_ok=True)
YT = work / "youtube.txt"
PAGE = work / "page.txt"
YT.write_text("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
PAGE.write_text("https://example.com/some/page")


def stroke(pts):
    """A freehand stroke through `pts`: down, a drag to each, up."""
    (x0, y0), rest = pts[0], pts[1:]
    return "\n".join([f"down {x0:.0f} {y0:.0f}"] + [f"dragto {x:.0f} {y:.0f}" for x, y in rest] + [f"up {rest[-1][0]:.0f} {rest[-1][1]:.0f}"])


def rough_rect(x, y, w, h):
    # the four sides with a wobble, back to the start a little past it
    pts = []
    for (ax, ay), (bx, by) in [((x, y), (x + w, y)), ((x + w, y), (x + w, y + h)), ((x + w, y + h), (x, y + h)), ((x, y + h), (x, y))]:
        for i in range(8):
            t = i / 8
            wob = 3 * math.sin(i * 1.7)
            pts.append((ax + (bx - ax) * t + (wob if ax == bx else 0), ay + (by - ay) * t + (wob if ay == by else 0)))
    pts.append((x + 6, y + 2))
    return pts


def rough_circle(cx, cy, r):
    return [(cx + (r + 3 * math.sin(i * 1.3)) * math.cos(i / 32 * 2 * math.pi), cy + (r + 3 * math.sin(i * 1.3)) * math.sin(i / 32 * 2 * math.pi)) for i in range(34)]


def steps():
    return f"""
clip text {YT}
move 120 160
key cmd-v
board-state embed
key escape
clip text {PAGE}
move 120 560
key cmd-v
board-state page
key escape
move 1000 900
wait 300
shot embeds
key shift-x
board-state tool
{stroke(rough_rect(720, 160, 260, 170))}
board-state rect
{stroke(rough_circle(850, 650, 110))}
board-state circle
move 1000 950
wait 300
shot shapes
key escape
origin window
click 794 68
wait 300
shot more-tools
click 663 176
origin board
board-state embed-tool
drag 300 660 600 860
wait 300
board-state embed-drawn
type https://example.com/some/page
key enter
wait 200
board-state placeholder
key escape
move 1000 950
wait 300
shot placeholder
"""


def script(body):
    s = "resize 1100 1000\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    s += "".join(f"{l}\nwait {20 if l.startswith('dragto') else 120}\n" for l in body.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out[m[1]] = m[2]
    return out


def run(name, look):
    lib = work / f"source-{name}"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": look, "english": True, "seen_version": "9.9.9"}))
    (work / f"script-{name}.txt").write_text(script(steps()))
    out = work / name
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"script-{name}.txt"), str(lib), str(out)], check=True, timeout=300)
    return out, states((out / "log").read_text(errors="replace"))


def main():
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    outs = []
    for look in ["light", "dark"]:
        out, s = run(look, look)
        outs.append(out)
        field = lambda k, f: (re.search(rf"\b{f}=(\[[^\]]*\]|\S+)", s.get(k, "")) or [None, None])[1]
        check(f"{look}: the YouTube link pastes as a selected 560×315 embed", "Embeddable/560x315" in field("embed", "shapes") and field("embed", "selected").startswith("[Embeddable"))
        check(f"{look}: a page that can't embed pastes as text", field("page", "shapes").count("Embeddable/") == 1 and "example.com" in field("page", "texts"))
        check(f"{look}: nothing was opened", field("page", "link_opened") in ("-", None))
        check(f"{look}: ⇧X picks the draw-to-shape tool", field("tool", "tool") == "Autoshape")
        check(f"{look}: the rough rectangle is a rectangle, not selected, the tool still on",
              "Rectangle/" in field("rect", "shapes") and field("rect", "selected") == "[]" and field("rect", "tool") == "Autoshape")
        check(f"{look}: the rough circle is an ellipse", "Ellipse/" in field("circle", "shapes"))
        check(f"{look}: 嵌入网页 from the menu picks the tool", field("embed-tool", "tool") == "Embeddable")
        check(f"{look}: a dragged-out embed is selected, its link field open", field("embed-drawn", "shapes").count("Embeddable/") == 2 and field("embed-drawn", "link_popup").endswith(":Editor"))
        check(f"{look}: the page's link is set on it, nothing opened", "example.com/some/page" in field("placeholder", "links") and field("placeholder", "link_opened") == "-")
    print(outs[0], "— look at embeds (the card), shapes, more-tools, placeholder")
    print(outs[1], "— the dark look: embeds, shapes, more-tools, placeholder")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
