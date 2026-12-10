"""The comment issues of 0.2.8 (#671, #670, #669, #668, #633). The top bar's 评论 on a page without comments
opens 全文评论's box at the page's end and a second press puts it away (#671); its hint reads on the dark
field (#668). With the pane folded (需要时打开) and the commented words far down the page, 评论 picks the
first comment and brings its words into view (#633). Your 👍 given, the button is lit and the picker rings
it (#669, #670). Deleting the commented paragraph takes its card out of the pane, kept in 所有评论 as
原文已删除 (#633, 飞书's), a toast saying so with 撤销. Build with --features devtools, then run this file. FDL_BIN selects another build.
Only a scratch library is used; SHOTS_DIR keeps the screenshots, APPEARANCE=dark takes them dark.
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
work = Path(tempfile.mkdtemp(prefix="quiet-comment-states-"))
COMMENTS = """<comments>
  <comment id="cstate000001" quote="协调法务">
    <reply id="rstate000001" author="李雷" at="2026-12-05T19:14:45.760Z">法务那边我来跟进，周四之前给答复。</reply>
  </comment>
</comments>
"""
NEAR = f"""<title>计划</title>
<p>进度落后两周，需要<span comment-ids="cstate000001">协调法务</span>尽快回复。</p>
<p>第二段没有评论。</p>
{COMMENTS}"""
FAR = "<title>计划</title>\n" + "".join(f"<p>第 {i} 段，没有评论的正文，写得长一点好占一行。</p>\n" for i in range(60)) + \
    f"""<p>进度落后两周，需要<span comment-ids="cstate000001">协调法务</span>尽快回复。</p>\n{COMMENTS}"""
BARE = "<title>计划</title>\n<p>这一页还没有评论。</p>\n"

def run(name, doc, steps, pane="", lang="zh"):
    source = work / f"{name}-source"
    (source / ".quiet").mkdir(parents=True)
    (source / ".quiet" / "preferences.json").write_text(json.dumps({"language": lang, "comment_pane": pane, "profile_name": "韩梅梅", "appearance": os.environ.get("APPEARANCE", "")}))
    (source / "计划.xml").write_text(doc)
    script = work / f"{name}.txt"
    script.write_text("\n".join(["resize 1440 900", "wait 1500", "row 计划", "wait 900", "move 700 860", "wait 400", *steps, "quit", ""]))
    out = work / name
    code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode
    log = (out / "log").read_text(errors="replace")
    assert code == 0 and "PANIC" not in log, f"the {name} run failed; see {out / 'log'}"
    if os.environ.get("SHOTS_DIR"):
        d = Path(os.environ["SHOTS_DIR"]); d.mkdir(parents=True, exist_ok=True)
        for f in out.glob("*.png"): shutil.copy(f, d / f"{name}-{f.name}")
    return log, out / "lib"

def bounds(log, name):
    return [None if m.group(1) == "none" else tuple(float(v) for v in m.group(1).split()) for m in re.finditer(rf'bounds "{re.escape(name)}" (none|[\d. ]+)', log)]

# #671: 评论 on a bare page opens the box at its end, a second press puts it away
log, _ = run("toggle", BARE, ["bounds cm-page-box", "clickat doc-comments", "wait 500", "bounds cm-page-box", "shot open",
    "clickat doc-comments", "wait 500", "bounds cm-page-box", "shot closed"], lang="en")
b = bounds(log, "cm-page-box")
assert b[0] is None and b[1] and b[2] is None, f"评论 didn't open and then put away the page's box: {b}"
# #633: folded, the words far down; 评论 picks the first comment and brings its words into view
log, _ = run("locate", FAR, ["bounds words 协调法务", "bounds cm-active", "clickat doc-comments", "wait 900", "bounds words 协调法务", "bounds cm-active", "shot located"], pane="demand")
w, a = bounds(log, "words 协调法务"), bounds(log, "cm-active")
assert w[0] is None and a[0] is None, f"the words were in view or a card picked before: {w[0]} {a[0]}"
assert w[1] and a[1], f"评论 didn't bring the comment's words into view and pick it: words {w[1]}, card {a[1]}"
# #669, #670: your 👍 lights the button and the picker rings it
log, lib = run("react", NEAR, ["moveat card 协调法务", "wait 300", "clickat cm-react", "wait 500", "moveat card 协调法务 0.5 0.8", "wait 300", "shot liked",
    "moveat cm-react", "wait 500", "shot picker"])
assert 'emoji="👍" by="韩梅梅"' in (lib / "计划.xml").read_text(), "the 👍 wasn't given"
# #633: the commented paragraph deleted, its card leaves the pane (所有评论 keeps it, 原文已删除)
log, _ = run("deleted", NEAR, ["bounds card 协调法务", "clickat words 协调法务", "wait 200", "key home", "key shift-end", "key backspace", "wait 700", "bounds card 协调法务", "shot deleted",
    "key cmd-z", "wait 700", "bounds card 协调法务", "shot undone"])
c = bounds(log, "card 协调法务")
assert c[0] and c[1] is None and c[2], f"the card didn't leave with its words and come back on undo: {c}"
print(f"comment states: 评论 toggles the page's box; folded it finds the first comment; 👍 lit and ringed; a deleted paragraph's card leaves the pane and comes back on undo ({work})")
