"""An Obsidian `.base` opened beside its folder's own table (#498), in a scratch vault.

Books holds three pages; 在读.base picks Books, keeps the ones being read, sorted by rating, and has a
formula Quiet can't show. The script opens Books as a folder table (all three rows), then the base
(two rows, and a toast that its formula isn't used), edits a rating in the base, and goes back to
Books: the page's file has the new rating, the base's file is byte for byte what it was, the folder
table still shows all three rows (the base's filter didn't land on it) and the new rating, and the
base still its two. Build with --features devtools (FDL_BIN selects the build). Needs Pillow;
SHOTS_DIR keeps the screenshots.
"""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from PIL import Image

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-obsidian-base-"))
src = work / "source"
(src / ".obsidian").mkdir(parents=True)
(src / "Books").mkdir()
(src / "Books" / "三体.md").write_text("---\nauthor: 刘慈欣\nrating: 5\nstatus: reading\n---\n")
(src / "Books" / "球状闪电.md").write_text("---\nauthor: 刘慈欣\nrating: 3\nstatus: done\n---\n")
(src / "Books" / "活着.md").write_text("---\nauthor: 余华\nrating: 4\nstatus: reading\n---\n")
base = """filters:
  and:
    - file.inFolder("Books")
formulas:
  ppu: "price / pages"
views:
  - type: table
    name: 在读
    filters:
      and:
        - 'status == "reading"'
    order:
      - file.name
      - author
      - rating
    sort:
      - property: rating
        direction: DESC
"""
(src / "在读.base").write_text(base)
# `wheel` makes a frame before each shot (an offscreen window draws when something happens);
# the rating of 活着, the base's second row, is at (850, 186)
script = work / "script.txt"
script.write_text("""resize 1100 800
wait 1500
row Books
wait 800
anchor page-view
wait 400
row Table
wait 1500
wheel 900 600 1
shot folder1
row 在读
wait 1200
wheel 900 600 1
shot base1
click 850 186
wait 300
type 2
key enter
wait 1500
row Books
wait 1500
wheel 900 600 1
shot folder2
row 在读
wait 1500
wheel 900 600 1
shot base2
quit
""")
out = work / "run"
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(src), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
lib = out / "lib"
assert "rating: 2\n" in (lib / "Books" / "活着.md").read_text(), "the edit in the base reached the page's file"
assert (lib / "在读.base").read_text() == base, "the base's file is never written"

def dark(name, box):
    im = Image.open(out / f"{name}.png").convert("L").crop(box)
    return sum(1 for p in im.get_flattened_data() if p < 100)

# a third row (球状闪电, done) in the folder table, not in the base: window y 210–236, x 290–480 (2x shots)
third = (580, 420, 960, 472)
assert dark("folder1", third) and dark("folder2", third), "the folder table shows every page"
assert not dark("base1", third) and not dark("base2", third), "the base keeps to the ones being read"
# the toast saying the formula isn't used, at the bottom of the window
assert dark("base1", (560, 1300, 2200, 1590)), "a toast says what of the base isn't used"
# 活着's rating in the folder table (row 2) now 2: the same as in the base, not the 4 it was
im = lambda n, b: Image.open(out / f"{n}.png").convert("L").crop(b)
assert list(im("folder2", (1780, 345, 1900, 400)).get_flattened_data()) != list(im("folder1", (1780, 345, 1900, 400)).get_flattened_data()), "the folder table took in the base's edit"
if os.environ.get("SHOTS_DIR"):
    for p in out.glob("*.png"): shutil.copy(p, Path(os.environ["SHOTS_DIR"]) / p.name)
print(f"obsidian base: its own views beside the folder table, an edit reaching the page and the other table ({out})")
