"""The "/" menu while an input method composes (group report, 2026-12-01).

With a Chinese input method on, what follows "/" is composed text until it is committed; the menu used
to close at the first composed letter, so `/table` or `/biao` found nothing and Enter only put the
letters in. Now composed text filters as typed text does, and after the commit the menu still holds the
match: Enter inserts it (表格 with its default size). The labels read in 拼音 too, so `biao` finds 表格.
Each case composes with `mark`, commits with `commit`, then presses Enter, and the page must hold a
table; Enter with nothing matched (`/zzz`) is a new line again; → on 表格 opens its size picker.

Build with --release --features devtools, then run this file. Needs Pillow. FDL_BIN selects another
build. Only a scratch library is used.
"""
from pathlib import Path
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-slash-ime-")
# Window points at 1100 wide: the first line at y 186; Enter after it gives the empty line "/" goes on.
OPEN = "resize 1100 800\nwait 1500\nrow Start\nwait 600\nclick 500 186\nkey end\nkey enter\ntype /\nwait 300\n"
runs = {
    "table": "mark t\nmark ta\nmark table\nwait 300\ncommit table\nwait 300\nkey enter\nwait 1500\nquit\n",
    "hanzi": "mark b\nmark bi\nmark biao\nwait 300\ncommit 表\nwait 300\nkey enter\nwait 1500\nquit\n",
    "pinyin": "mark biaog\nwait 300\ncommit biaog\nwait 300\nkey enter\nwait 1500\nquit\n",
    "none": "type zzz\nwait 300\nkey enter\ntype after\nwait 1500\nquit\n",
    "picker": "type table\nwait 300\nkey right\nwait 400\nshot picker\nkey left\nwait 400\nshot shut\nkey escape\nquit\n",
}


def page(name):
    source = work / f"{name}-source"
    (source / "Inbox").mkdir(parents=True)
    (source / "Inbox" / "Start.xml").write_text("<title>Start</title>\n<p>first line</p>\n")
    script = work / f"{name}.txt"
    script.write_text(OPEN + runs[name])
    out = work / name
    assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
    return (out / "lib" / "Inbox" / "Start.xml").read_text(), out


for name in ("table", "hanzi", "pinyin"):
    xml, out = page(name)
    assert "<table" in xml and "<p>/" not in xml, f"{name}: Enter after the commit should insert 表格: {xml!r}; see {out}"
xml, out = page("none")
assert "<table" not in xml and "<p>/zzz</p>" in xml and "<p>after</p>" in xml, f"Enter with nothing matched should be a new line: {xml!r}; see {out}"
_, out = page("picker")
# 表格's 9×9 grid hangs right of the menu: a cell at (660, 240) is drawn while it is open, not after ←
cell = lambda n: Image.open(out / f"{n}.png").convert("RGB").getpixel((660 * 2, 240 * 2))
assert max(cell("picker")) < 250 and min(cell("shut")) > 250, f"→ should open 表格's size picker and ← shut it: {out}"
print(f"slash ime: composed text filters, Enter after the commit inserts, no match is a new line, → picks a size ({work})")
