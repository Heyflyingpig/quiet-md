"""New pictures' alignment and pictures inserted together (#606, #603).

In a scratch library with 设置 › 编辑 › 插入图片的对齐方式 at 靠左: one picture dropped from the Finder sits at
the left; four dropped at once come in as a row of three side by side (a grid of equal columns) and the
fourth on its own; two pasted at once make a row of two (shots `gallery`, `pasted`). Build with --release
--features devtools, then run this file. Needs Pillow. SHOTS_DIR keeps the screenshots.
"""
from pathlib import Path
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-image-gallery-"))
src, drop = work / "source", work / "drop"
(src / ".quiet").mkdir(parents=True)
drop.mkdir()
colours = [(70, 130, 200), (60, 170, 110), (220, 90, 80), (240, 170, 60), (130, 90, 200), (90, 90, 90), (30, 160, 180)]
for i, c in enumerate(colours):
    im = Image.new("RGB", (480, 320), c); ImageDraw.Draw(im).ellipse((160, 80, 320, 240), fill=(250, 230, 120)); im.save(drop / f"p{i}.png")
(src / ".quiet" / "preferences.json").write_text(json.dumps({"theme": "craft", "appearance": "light", "english": False, "seen_version": "9.9.9",
                                                             "auto_update": False, "quick_hotkey": False, "image_align": "left"}))
(src / "图库.xml").write_text('<title>图库</title>\n<p>第一段。</p>\n<p>第二段。</p>\n<p></p>\n')

four = "|".join(str(drop / f"p{i}.png") for i in range(1, 5))
script = work / "run.txt"
script.write_text(f"""resize 1280 800
wait 2500
row 图库
wait 3000
filedrag 700 300 {drop / 'p0.png'}
filedrop 700 300
wait 2000
key cmd-down
filedrag 700 700 {four}
filedrop 700 700
wait 2500
move 1260 780
shot gallery
key cmd-down
clip image {drop / 'p5.png'}
clip image {drop / 'p6.png'}
key cmd-v
wait 2000
move 1260 780
shot pasted
key cmd-s
wait 1500
quit
""")
out = work / "out"
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(src), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
xml = (out / "lib" / "图库.xml").read_text()
fails = []
single = re.search(r'<img [^>]*p0\.png"[^>]*>', xml)
if not single or 'align="left"' not in single.group(0):
    fails.append(f"a dropped picture isn't at the left with 插入图片的对齐方式 at 靠左:\n{xml}")
grids = re.findall(r"<grid>(.*?)</grid>", xml, re.S)
rows = [g.count("<column") for g in grids]
if rows[:1] != [3] or not all(f"p{i}.png" in grids[0] for i in (1, 2, 3)):
    fails.append(f"four pictures dropped at once don't start with a row of three ({rows}):\n{xml}")
if re.search(r"<grid>(?:(?!</grid>).)*p4\.png", xml, re.S):
    fails.append(f"the fourth picture should stand alone, not in a row:\n{xml}")
if 2 not in rows[1:]:
    fails.append(f"two pictures pasted at once don't make a row of two ({rows}):\n{xml}")
if os.environ.get("SHOTS_DIR"):
    for p in out.glob("*.png"):
        shutil.copy(p, Path(os.environ["SHOTS_DIR"]) / p.name)
assert not fails, "\n".join(fails)
print(f"image gallery: new pictures at the left, four dropped make a row of three and one, two pasted a row of two ({work})")
