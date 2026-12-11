"""框选 (group report, 2026-12-01): a drag that starts in the page's margin selects the blocks it spans, as Feishu's does.

Five paragraphs, one to five. Pressing in the right margin by 二 and dragging down to 四 draws the box
and selects 二–四; Backspace deletes them, leaving 一 and 五. From the left margin (between the
sidebar and the handles' lane) dragging up from 四 to 二 selects the same three, the other way round.
A press in the margin that doesn't move is a click, as before: the caret lands on the nearest line and
typing goes into it.

Build with --release --features devtools, then run this file. Needs Pillow. FDL_BIN selects another
build. Only a scratch library is used.
"""
from pathlib import Path
import re
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-marquee-")
PAGE = "<title>Start</title>\n<p>one</p>\n<p>two</p>\n<p>three</p>\n<p>four</p>\n<p>five</p>\n"
# Window points at 1400 wide: the text column runs from x 428 to about 1150, the paragraphs' lines at
# y 186 (one), 220, 254, 288 and 322 (five); the sidebar ends at 280 and the handles' lane starts near 380.
OPEN = "resize 1400 900\nwait 1500\nrow Start\nwait 600\n"
runs = {
    "down": "down 1330 218\ndragto 1320 240\ndragto 1310 270\ndragto 1300 290\nwait 300\nshot during\nup 1300 290\nwait 300\nkey backspace\nwait 1500\nquit\n",
    "up": "down 330 290\ndragto 332 270\ndragto 334 240\ndragto 336 218\nwait 300\nup 336 218\nwait 300\nkey backspace\nwait 1500\nquit\n",
    "click": "down 1330 254\nup 1330 254\nwait 300\ntype X\nwait 1500\nquit\n",
}


def page(name):
    source = work / f"{name}-source"
    (source / "Inbox").mkdir(parents=True)
    (source / "Inbox" / "Start.xml").write_text(PAGE)
    script = work / f"{name}.txt"
    script.write_text(OPEN + runs[name])
    out = work / name
    assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
    return re.findall(r"<p>(.*?)</p>", (out / "lib" / "Inbox" / "Start.xml").read_text()), out


left, out = page("down")
assert left == ["one", "five"], f"the marquee from the right margin should take 二–四: {left}; see {out}"
shot = Image.open(out / "during.png").convert("RGB")
# the box (the selected fill) where the pointer went, and 三's line filled as selected
assert shot.getpixel((1315 * 2, 254 * 2))[0] < 250, f"no box in the margin: {out}/during.png"
assert shot.getpixel((800 * 2, 254 * 2))[0] < 250, f"三 isn't shown selected: {out}/during.png"
left, out = page("up")
assert left == ["one", "five"], f"the marquee up from the left margin should take 二–四: {left}; see {out}"
left, out = page("click")
assert len(left) == 5 and any("X" in p for p in left), f"a click in the margin should put the caret on a line: {left}; see {out}"
print(f"marquee: right margin down and left margin up select 二–四, a click is a click ({work})")
