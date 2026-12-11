"""A code block's language list keeps its button in view (#573).

Hover a code block, click its language button (Go) and move the pointer away from the block.
The list stays open, as a popover does until a click away or Esc, and the toolbar it hangs from
must stay drawn with it: it used to fade out with the hover, leaving the list floating alone.

Build with --release --features devtools, then run this file. Needs Pillow. FDL_BIN selects another
build. Only a scratch library is used.
"""
from pathlib import Path
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-code-lang-")
source = work / "source"
(source / "Inbox").mkdir(parents=True)
(source / "Inbox" / "Start.md").write_text("# Start\n\n段落\n\n```go\npackage main\n\nfunc main() {\n}\n```\n\n结尾\n")
run_dir = work / "run"
script = work / "script.txt"
# Window points at 1000 wide: the code block spans y 288–443; its toolbar's language button (Go)
# is at (717, 309) while the block is hovered; the list hangs below it.
script.write_text("""resize 1000 760
wait 2000
row Start
wait 800
move 700 380
wait 300
move 705 385
wait 500
click 717 309
wait 600
move 450 640
wait 300
move 440 700
wait 800
shot away
""")
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(run_dir)]).returncode == 0, f"the run failed; see {run_dir / 'log'}"
img = Image.open(run_dir / "away.png").convert("RGB")
ink = lambda box: sum(1 for x in range(box[0], box[2]) for y in range(box[1], box[3]) if max(img.getpixel((x, y))) < 110)
# the list: its search field and rows below the button
assert ink((1440, 700, 1900, 1150)) > 200, f"the language list closed: {run_dir}/away.png"
# the button's "Go", dark on the block's gray
assert ink((1396, 600, 1450, 636)) > 30, f"the toolbar faded out under its open list: {run_dir}/away.png"
print(f"code block language list: open with its button in view ({run_dir})")
