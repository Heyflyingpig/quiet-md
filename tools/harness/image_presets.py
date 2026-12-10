"""A picture's width presets and SVG pictures (#639, #648).

In a scratch library: a click on the picture shows its toolbar with 25% / 50% / 75% / 100%; 50% makes it
half the page (820 → 410) in one step (shots `presets`, `half`). SVG code pasted from the
clipboard (ChatGPT's 复制 on an SVG block) and an SVG file dropped from the Finder come in as PNGs drawn from
them, shown at the SVG's own width (shot `svg`). Build with --release --features devtools, then run this
file. Needs Pillow. SHOTS_DIR keeps the screenshots.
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
work = Path(tempfile.mkdtemp(prefix="quiet-image-presets-"))
src = work / "source"
(src / ".assets").mkdir(parents=True)
(src / ".quiet").mkdir()
im = Image.new("RGB", (600, 300), (70, 130, 200)); ImageDraw.Draw(im).ellipse((200, 50, 400, 250), fill=(250, 200, 60)); im.save(src / ".assets" / "a.png")
(src / ".quiet" / "preferences.json").write_text(json.dumps({"theme": "craft", "appearance": "light", "english": False, "seen_version": "9.9.9",
                                                             "auto_update": False, "quick_hotkey": False}))
(src / "图片.xml").write_text('<title>图片</title>\n<p>上面一段文字。</p>\n<img path=".assets/a.png" align="left"/>\n<p>下面一段。</p>\n<p></p>\n')
svg = ('<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">'
       '<rect width="200" height="100" rx="16" fill="#7c3aed"/><circle cx="50" cy="50" r="30" fill="#fde047"/>'
       '<path d="M100 30h70v40h-70z" fill="#fff"/></svg>')
(work / "code.svg").write_text(svg)
(work / "pick.svg").write_text(svg.replace("#7c3aed", "#059669"))


def run(name, steps):
    script = work / f"{name}.txt"
    script.write_text("resize 1280 800\nwait 2500\nrow 图片\nwait 3000\nmove 1260 780\n" + steps + "\nkey cmd-s\nwait 1500\nquit\n")
    out = work / name
    assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(src), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
    return out, (out / "lib" / "图片.xml").read_text()


fails = []
# At 1280 × 800 the 600-wide picture spans about x 370–970, y 240–540.
first, xml = run("presets", """click 660 400
wait 800
shot presets""")
second, xml2 = run("half", """click 660 400
wait 800
click 640 186
wait 1200
move 1260 780
wait 500
shot half""")
if not re.search(r'<img path=".assets/a.png" width="410"', xml2):
    fails.append(f"50% doesn't make the picture half the page wide:\n{xml2}")
third, xml3 = run("svg", f"""click 700 580
key cmd-right
key enter
clip text {work / 'code.svg'}
key cmd-v
wait 1500
filedrag 600 700 {work / 'pick.svg'}
filedrop 600 700
wait 2500
move 1260 780
wait 500
shot svg""")
pngs = re.findall(r'<img (?:src|path)="(.assets/[^"]+\.png)" width="200"', xml3)
if len(pngs) < 2:
    fails.append(f"pasted SVG code and a dropped SVG file didn't both come in as 200-wide PNGs:\n{xml3}")
for p in pngs:
    w, h = Image.open(third / "lib" / p).size
    if (w, h) != (512, 256):
        fails.append(f"{p} is {w}×{h}, not drawn sharp at 512×256")
if os.environ.get("SHOTS_DIR"):
    for out in (first, second, third):
        for p in out.glob("*.png"):
            shutil.copy(p, Path(os.environ["SHOTS_DIR"]) / p.name)
assert not fails, "\n".join(fails)
print(f"image presets: 50% halves the picture, SVG code and files come in as sharp PNGs ({work})")
