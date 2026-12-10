"""Words in a comment card selected with the pointer and copied (0.2.6): a drag over a reply selects its
words without picking the card or moving it, ⌘C copies them, the card's right-click menu offers 复制 and copies
the same, a double click selects a word, and a plain click still picks the card (it grows its reply box in
place). The simulated clipboard (`clip`) is read back with `clip save`. Build with --release --features
devtools, then run this file. FDL_BIN selects another build. Only a scratch library is used.
"""
from pathlib import Path
import re
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-comment-select-"))
source = work / "source"
source.mkdir(parents=True)
REPLY = "法务那边我来跟进周四之前给答复"
(source / "计划.xml").write_text(f"""<title>计划</title>
<p>进度落后两周，需要<span comment-ids="cselect00001">协调法务</span>尽快回复。</p>
<comments>
  <comment id="cselect00001" quote="协调法务">
    <reply id="rselect00001" author="Claude" at="2026-12-05T19:14:45.760Z">{REPLY}</reply>
  </comment>
</comments>
""")
out = work / "run"
copied, menu_copied, word = work / "copied.txt", work / "menu.txt", work / "word.txt"
card = "card 协调法务"
script = work / "script.txt"
# the reply's line is about 70% down the card at rest; its words start 48 points in
script.write_text("\n".join([
    "resize 1440 900", "wait 1500", "row 计划", "wait 800", "move 700 850", "wait 300", "clip clear",
    f"bounds {card}",
    f"downat {card} 0.2 0.7", f"dragat {card} 0.45 0.7", f"dragat {card} 0.55 0.7", f"upat {card} 0.55 0.7", "wait 300",
    f"bounds {card}", "shot dragged",
    "key cmd-c", "wait 200", f"clip save {copied}",
    f"rclickat {card} 0.4 0.7", "wait 400", "shot menu", "row Copy", "wait 300", f"clip save {menu_copied}",
    f"dclickat {card} 0.3 0.7", "wait 200", "shot dclicked",
    "key cmd-c", "wait 200", f"clip save {word}",
    "move 700 850", "wait 300",
    f"clickat {card} 0.9 0.3", "wait 700", f"bounds {card}", "shot picked",
    "quit", ""]))
code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode
log = (out / "log").read_text(errors="replace")
assert code == 0 and "PANIC" not in log, f"the run failed; see {out / 'log'}"
boxes = [tuple(float(v) for v in m.groups()) for m in re.finditer(r'bounds "card 协调法务" ([\d.]+) ([\d.]+) ([\d.]+) ([\d.]+)', log)]
assert len(boxes) == 3, boxes
assert boxes[1] == boxes[0], f"dragging over its words moved or picked the card: {boxes[0]} -> {boxes[1]}"
got = copied.read_text()
assert got and got in REPLY and len(got) >= 3, f"⌘C copied {got!r}, not some of the reply's words"
assert menu_copied.read_text() == got, f"复制 in the card's menu copied {menu_copied.read_text()!r}, ⌘C {got!r}"
w = word.read_text()
assert w and w in REPLY and len(w) <= 2, f"a double click selected {w!r}, not a word"
assert boxes[2][1] == boxes[0][1] and boxes[2][3] > boxes[0][3], f"a click didn't pick the card in place: {boxes[0]} -> {boxes[2]}"
print(f"comment words: dragged {got!r} copied by ⌘C and 复制, a double click {w!r}, a click picks the card ({out})")
