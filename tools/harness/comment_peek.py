"""评论栏 需要时打开 and the card a comment's words bring up (0.2.7, 晚茶与夏 after 思源). With 设置 › 编辑 ›
评论栏 at 需要时打开 a page with comments opens without the pane (nor marks in the margin); the pointer resting
on commented words brings up a card under them (who, when, the words, 回复 and 解决), which stays while the
pointer is on it, and a click on it opens the pane at that comment. At 始终显示 (the default) the pane is there
and the words light its card instead of bringing one up. On a phone (FDL_TOUCH) a long press on the words brings the card up. Build with --release --features devtools, then run
this file. FDL_BIN selects another build. Only a scratch library is used; SHOTS_DIR keeps the screenshots,
APPEARANCE=dark takes them dark.
"""
from pathlib import Path
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-comment-peek-"))
DOC = """<title>计划</title>
<p>进度落后两周，需要<span comment-ids="cpeek0000001">协调法务</span>尽快回复，否则十二月的发布要推迟。</p>
<p>第二段没有评论。</p>
<comments>
  <comment id="cpeek0000001" quote="协调法务">
    <reply id="rpeek0000001" author="韩梅梅" at="2026-12-05T19:14:45.760Z">法务那边我来跟进，周四之前给答复，合同的第三条还要再看一下。</reply>
    <reply id="rpeek0000002" author="李雷" at="2026-12-05T19:20:45.760Z">好的</reply>
  </comment>
</comments>
"""

def run(name, pane, steps):
    source = work / f"{name}-source"
    (source / ".quiet").mkdir(parents=True)
    (source / ".quiet" / "preferences.json").write_text(json.dumps({"language": "zh", "comment_pane": pane, "appearance": os.environ.get("APPEARANCE", "")}))
    (source / "计划.xml").write_text(DOC)
    script = work / f"{name}.txt"
    script.write_text("\n".join(["resize 1440 900", "wait 1500", "row 计划", "wait 900", "move 700 860", "wait 400", *steps, "quit", ""]))
    out = work / name
    code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode
    log = (out / "log").read_text(errors="replace")
    assert code == 0 and "PANIC" not in log, f"the {name} run failed; see {out / 'log'}"
    if os.environ.get("SHOTS_DIR"):
        d = Path(os.environ["SHOTS_DIR"]); d.mkdir(parents=True, exist_ok=True)
        for f in out.glob("*.png"): shutil.copy(f, d / f"{name}-{f.name}")
    return log

def bounds(log, name):
    return [None if m.group(1) == "none" else tuple(float(v) for v in m.group(1).split()) for m in re.finditer(rf'bounds "{re.escape(name)}" (none|[\d. ]+)', log)]

card, words, peek = "card 协调法务", "words 协调法务", "cm-peek"
demand = run("demand", "demand", [
    f"bounds {card}", f"bounds {words}", "shot folded",
    f"moveat {words}", "wait 100", f"bounds {peek}", "wait 600", f"bounds {peek}", "shot peek",
    f"moveat {peek} 0.5 0.4", "wait 600", f"bounds {peek}",
    f"clickat {peek} 0.5 0.4", "wait 600", f"bounds {peek}", f"bounds {card}", "shot opened"])
c, w, p = bounds(demand, card), bounds(demand, words), bounds(demand, peek)
assert c[0] is None, f"需要时打开 opened the pane on its own: {c[0]}"
assert w[0], "the commented words weren't found on the page"
assert p[0] is None and p[1], f"the card didn't come up after the pointer rested on the words: {p[:2]}"
assert p[1][1] >= w[0][1] + w[0][3] or p[1][1] + p[1][3] <= w[0][1], f"the card covers the words: {p[1]} over {w[0]}"
assert p[2] == p[1], f"the card went with the pointer on it: {p[1]} -> {p[2]}"
assert p[3] is None and c[1], f"a click on the card didn't open the pane at it: card {p[3]}, pane card {c[1]}"
always = run("always", "", [
    f"bounds {card}", f"moveat {words}", "wait 700", f"bounds {peek}", "shot lit"])
c, p = bounds(always, card), bounds(always, peek)
assert c[0], "始终显示 didn't show the pane"
assert p[0] is None, f"with the pane showing the words brought up a card as well: {p[0]}"
# a phone: a long press on the words brings the card up (FDL_TOUCH: touch as on iOS)
x, y = round(w[0][0] + w[0][2] / 2), round(w[0][1] + w[0][3] / 2)
os.environ["FDL_TOUCH"] = "1"
held = run("touch", "demand", [f"tdown {x} {y}", "wait 900", f"tup {x} {y}", "wait 500", f"bounds {peek}", "shot held"])
del os.environ["FDL_TOUCH"]
assert bounds(held, peek)[0], "a long press on the words didn't bring up their card"
print(f"comment peek: a long press brings it up on a phone; 需要时打开 folded, the card up after a rest and kept under the pointer, a click opens the pane; 始终显示 lights its card ({work})")
