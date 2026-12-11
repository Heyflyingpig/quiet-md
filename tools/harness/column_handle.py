"""A block's handle in a 分栏 column after the first stays in the column gap (group report, 2026-12-07:
「分栏模式下，这个功能小按钮被遮挡了」).

The full handle (type glyph and grip, 42 wide at −48) of a block in the second or third column lay over
the end of the column before's text. It is now the grip alone, 20 wide at −22 (Feishu's `.narrow-margin`
handle): hovering the right column's first paragraph leaves every letter of the left column where it was,
shows the grip in the gap, and a click on the grip opens the block menu; the same in a three-column grid.
Build with --release --features devtools, then run this file. Needs Pillow. FDL_BIN selects another
build. Only a scratch library is used; SHOTS_DIR keeps the screenshots there.
"""
from pathlib import Path
import os
import shutil
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-column-handle-")
source = work / "source"
source.mkdir()
(source / "分栏.xml").write_text(
    "<title>分栏</title>\n<p>正文第一段，用来对照手柄的位置。</p>\n"
    '<grid><column width-ratio="0.5"><p>左栏第一段文字，左栏文字比较长一点会换行，看看手柄在哪里。</p><ul><li><p>左栏列表</p></li></ul></column>'
    '<column width-ratio="0.5"><p>右栏第一段文字，右栏手柄应该完整显示。</p><h2>右栏标题</h2><ul><li><p>右栏列表</p></li></ul></column></grid>\n'
    '<grid><column width-ratio="0.3333"><p>三栏一的文字，长一点的一段</p></column><column width-ratio="0.3333"><p>三栏二的文字</p></column>'
    '<column width-ratio="0.3334"><p>三栏三的文字</p></column></grid>\n<p>结尾</p>\n')
script = work / "script.txt"
# At 1280 × 800: the right column's text starts at x 793 (its first line at y 221), the left column's
# first line ends near 762; the third column's text starts at 932 (y 342).
script.write_text("resize 1280 800\nwait 2500\nrow 分栏\nwait 1500\nmove 1260 780\nwait 400\nshot plain\n"
                  "move 900 221\nwait 400\nshot right\nmove 781 221\nwait 400\nshot on_grip\nclick 781 221\nwait 500\nshot menu\n"
                  "key escape\nwait 300\nmove 1000 342\nwait 400\nshot third\nquit\n")
out = work / "run"
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
shot = lambda n: Image.open(out / f"{n}.png").convert("L")
plain, right, on_grip, menu, third = map(shot, ["plain", "right", "on_grip", "menu", "third"])
s = plain.width // 1280

def changed(a, b, x0, x1, y0, y1):
    """Points that differ by more than the column's hover tint (and the text's edges over it) does."""
    return [(x, y) for x in range(x0 * s, x1 * s) for y in range(y0 * s, y1 * s) if abs(a.getpixel((x, y)) - b.getpixel((x, y))) > 60]

def ink(im, x0, x1, y0, y1, level=120):
    return {(x, y) for x in range(x0 * s, x1 * s) for y in range(y0 * s, y1 * s) if im.getpixel((x, y)) < level}

# The left column's first line, up to the gap: the same letters with the right column hovered.
for name, im in [("right", right), ("on_grip", on_grip)]:
    assert not changed(im, plain, 700, 769, 208, 234), f"the handle covers the left column's text: {out}/{name}.png"
# The grip in the gap (its dots, muted), nothing there without the hover.
assert not ink(plain, 771, 792, 208, 234, 200), f"something in the gap unhovered: {out}/plain.png"
assert ink(right, 771, 792, 208, 234, 200), f"no grip in the gap: {out}/right.png"
# A click on it opens the block menu below it (the rows of 转换为).
assert len(changed(menu, plain, 771, 1100, 240, 300)) > 2000, f"no block menu: {out}/menu.png"
# Three columns: the third column's grip in its gap, the second column's text untouched.
assert ink(third, 910, 931, 330, 354, 200), f"no grip before the third column: {out}/third.png"
assert not changed(third, plain, 640, 909, 330, 354), f"the handle covers the second column's text: {out}/third.png"
if os.environ.get("SHOTS_DIR"):
    for n in ["plain", "right", "on_grip", "menu", "third"]:
        shutil.copy(out / f"{n}.png", Path(os.environ["SHOTS_DIR"]) / f"{n}.png")
print(f"column handle: the grip stays in the column gap, the text before it untouched ({out})")
