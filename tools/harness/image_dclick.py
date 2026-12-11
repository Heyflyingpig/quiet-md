"""A double click on a picture opens the viewer, in a Markdown page and a Quiet page alike (group report,
2026-12-07: 「md 格式，双击无法查看图片，需要分 2 次点击，且间隔不能太快」).

The first click selects the picture; only a click with a click count of 1 on the selected picture opened
the viewer, so the second click of a double click (count 2) did nothing, and two clicks opened it only
when they came far enough apart not to count as a double click. Now the second click of a double click
opens it too (as in Feishu). For each page: a double click on the unselected picture shows the viewer
(its dark backdrop over the page), Esc closes it; with the caret moved off it, two clicks far apart
(select, then a click on the selected picture) open it as before; and a double click on the picture
selected already opens the viewer and leaves it open (its second click lands on the viewer, which a
click closes on release). Build with --release --features devtools, then run this file. Needs Pillow.
FDL_BIN selects another build. Only a scratch library is used; SHOTS_DIR keeps the screenshots there.
"""
from pathlib import Path
import os
import shutil
import subprocess
import sys

from PIL import Image, ImageDraw
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-image-dclick-")
source = work / "source"
(source / ".assets").mkdir(parents=True)
pic = Image.new("RGB", (600, 300), (70, 130, 200))
ImageDraw.Draw(pic).ellipse((200, 50, 400, 250), fill=(250, 200, 60))
pic.save(source / ".assets" / "pic.png")
(source / "图片 md.md").write_text("# 图片 md\n\n上面一段文字。\n\n![](.assets/pic.png)\n\n下面一段文字。\n")
(source / "图片原生.xml").write_text('<title>图片原生</title>\n<p>上面一段文字。</p>\n<img path=".assets/pic.png" align="left"/>\n<p>下面一段文字。</p>\n')
# At 1280 × 800 the picture spans about x 455–1020, y 265–547; 1000 700 is below the last line.
PIC = os.environ.get("PIC_AT", "560 330")
steps = ["resize 1280 800", "wait 2500"]
for name, row in [("md", "图片 md"), ("xml", "图片原生")]:
    steps += [f"row {row}", "wait 1500", "move 1260 780", "wait 300", f"shot {name}_plain",
              f"dclick {PIC}", "wait 900", f"shot {name}_dclick",
              "key escape", "wait 900", f"shot {name}_closed",
              "click 1000 700", "wait 600", f"click {PIC}", "wait 900", f"click {PIC}", "wait 900", f"shot {name}_click", "key escape", "wait 900",
              # selected already: the first click opens the viewer, the second (count 2) lands on it once drawn
              "click 1000 700", "wait 600", f"click {PIC}", "wait 900",
              f"down {PIC} 1", f"up {PIC} 1", "wait 150", f"down {PIC} 2", f"up {PIC} 2", "wait 900",
              f"shot {name}_selected", "key escape", "wait 900",
              "move 1260 780", "click 1260 780", "wait 300"]
steps.append("quit")
script = work / "script.txt"
script.write_text("\n".join(steps) + "\n")
out = work / "run"
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
shot = lambda n: Image.open(out / f"{n}.png").convert("L")

def dark(im):
    """Share of the window's top and bottom strips, sampled, darker than the page: the viewer's backdrop
    covers them (the picture, fitted, fills the middle)."""
    w, h = im.size
    pts = [(x, y) for x in range(w // 40, w, w // 20) for y in (h * 3 // 100, h * 96 // 100)]
    return sum(im.getpixel(p) < 90 for p in pts) / len(pts)

fails = []
for name in ["md", "xml"]:
    plain, dcl, closed, cl, sel = (shot(f"{name}_{k}") for k in ["plain", "dclick", "closed", "click", "selected"])
    assert dark(plain) < 0.1, f"the page is dark before any click: {out}/{name}_plain.png"
    if dark(dcl) < 0.8: fails.append(f"{name}: a double click didn't open the viewer ({out}/{name}_dclick.png)")
    if dark(closed) > 0.1: fails.append(f"{name}: Esc didn't close the viewer ({out}/{name}_closed.png)")
    if dark(cl) < 0.8: fails.append(f"{name}: two separate clicks didn't open the viewer ({out}/{name}_click.png)")
    if dark(sel) < 0.8: fails.append(f"{name}: a double click on the selected picture didn't leave the viewer open ({out}/{name}_selected.png)")
if os.environ.get("SHOTS_DIR"):
    for p in out.glob("*.png"):
        shutil.copy(p, Path(os.environ["SHOTS_DIR"]) / p.name)
assert not fails, "\n".join(fails)
print(f"image double click: the viewer opens in the Markdown and the Quiet page ({out})")
