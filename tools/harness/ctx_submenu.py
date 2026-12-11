"""A right-click menu's submenu stays open with the pointer in it (#567).

Right-click a paragraph, hover 插入 (Insert), then move right along its row, over its chevron,
across the gap and into the submenu's first row, 链接 (Link). The submenu must still be open
there, with 链接 lit: its rows used to shut it as the pointer reached them.

Build with --release --features devtools, then run this file. Needs Pillow. FDL_BIN selects another
build. Only a scratch library is used.
"""
from pathlib import Path
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-ctx-submenu-")
source = work / "source"
(source / "Inbox").mkdir(parents=True)
(source / "Inbox" / "Start.md").write_text("# Start\n\n第一段文字，右键这里。\n\n第二段\n\n第三段\n")
run_dir = work / "run"
script = work / "script.txt"
# Window points at 1000 wide: the menu opens at the right-click (400,140); 插入 is its row at
# y 249–281 (x 404–652) and the submenu opens right of it at x 660, its first row from y 253.
script.write_text("""resize 1000 760
wait 2000
row Start
wait 800
rclick 400 140
wait 500
move 450 262
move 455 265
wait 500
move 560 265
move 636 265
wait 300
move 652 266
move 664 268
wait 200
move 690 272
move 720 275
wait 400
shot inside
""")
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(run_dir)]).returncode == 0, f"the run failed; see {run_dir / 'log'}"
# (the lit row's fill, far right in 链接's row, where the page would be white)
r, g, b = Image.open(run_dir / "inside.png").convert("RGB").getpixel((1800, 540))
assert max(r, g, b) < 252, f"the submenu shut, or its first row isn't lit, with the pointer in it: {run_dir}/inside.png"
print(f"right-click submenu: open and lit with the pointer in it ({run_dir})")
