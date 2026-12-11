"""A dialog's title wraps (#521): 删除 on a page with a very long name used to run its name out past the dialog's edge.

The confirmation for a page whose name is two lines' worth of English and Chinese must keep the name inside
the dialog: right of the dialog (window x 750 on, at 1100 wide) the title's line shows no text. Build with
--release --features devtools, then run this file. Needs Pillow. FDL_BIN selects another build. Only a
scratch library is used.
"""
from pathlib import Path
import subprocess
import sys

from PIL import Image
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-dialog-title-")
title = "A very long document name that keeps going and going to see whether the confirmation dialog wraps it properly 一个非常非常长的中文文档名称用来测试删除确认框"
source = work / "source"
(source / "Inbox").mkdir(parents=True)
(source / "Inbox" / "Long.xml").write_text(f"<title>{title}</title>\n<p>x</p>\n")
script = work / "script.txt"
# the row's right-click menu: 删除 at (204, 414)
script.write_text(f"resize 1100 800\nwait 1500\nrrow {title}\nwait 500\nclick 204 414\nwait 500\nshot dialog\nkey escape\nquit\n")
out = work / "run"
assert subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode == 0, f"the run failed; see {out / 'log'}"
im = Image.open(out / "dialog.png").convert("L")
# the dialog spans window x 175–750; its first line sits near y 347 when the title wraps or not
dark = [(x, y) for x in range(755 * 2, 1080 * 2, 2) for y in range(330 * 2, 360 * 2, 2) if im.getpixel((x, y)) < 120]
assert not dark, f"the title runs past the dialog: {out}/dialog.png"
print(f"dialog title: a long page name wraps inside the dialog ({out})")
