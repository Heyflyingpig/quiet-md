"""Paste as chart and Mermaid on the 画板, board-parity block P12 (docs/design/board-parity.md),
in a disposable library, read back from `board-state` log lines and screenshots:

- TSV on the (simulated) clipboard and ⌘V opens 粘贴图表 with bar, line, radar and plain text; 条形图 puts the chart in, not grouped (as upstream), one ⌘Z taking it all
  away again.
- 粘贴为纯文本 (⇧⌘V) of the same text pastes text, no dialog.
- The command palette's Mermaid 至 Excalidraw... opens the dialog; `flowchart LR; A-->B;
  B-->C{ok?}` typed in previews, ⌘↩ inserts two rectangles and a diamond with two arrows bound
  to them, one undo step.
- A Mermaid flowchart pasted with ⌘V is converted at once (as upstream).
- A chart put in across a frame's edge stays out of the frame whole (0.2.8 put the part that
  overlapped in, and the frame clipped its tallest bar, title and axis away); one put in inside
  a frame goes in whole.
- The more-tools menu's Generate › Mermaid to Excalidraw opens the dialog too.

(A field takes `type` only once a `shot` has drawn it: each `type` follows one.)

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_PASTE_CHART_OUT): the dialogs
and what they put in, light and dark.
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(os.environ.get("BOARD_PASTE_CHART_OUT") or tempfile.mkdtemp(prefix="quiet-board-paste-chart-"))
work.mkdir(parents=True, exist_ok=True)
TSV = work / "sales.tsv"
TSV.write_text("Month\tSales\nJan\t10\nFeb\t20\nMar\t15\nApr\t25\n")
FLOW = work / "flow.txt"
FLOW.write_text("flowchart TD\n  Start --> Stop\n")

FULL = f"""
move 500 400
clip text {TSV}
key cmd-v
wait 600
board-state charts
shot charts
anchor board-chart-bar
wait 400
board-state bar
shot bar
key cmd-z
board-state undone
clip text {TSV}
key cmd-shift-v
wait 300
board-state plain
key cmd-z
key cmd-/
wait 300
shot palette
type mermaid
key enter
wait 500
board-state dialog
shot mermaid-example
key cmd-a
type flowchart LR; A-->B; B-->C{{ok?}}
wait 500
board-state preview
shot mermaid
key cmd-enter
wait 500
board-state inserted
shot inserted
key cmd-z
board-state flow-undone
move 500 400
clip text {FLOW}
key cmd-v
wait 500
board-state pasted-flow
key cmd-z
anchor board-extra-tools
wait 200
shot extra-tools
row Mermaid to Excalidraw
wait 400
board-state from-menu
key escape
board-state closed
"""

DARK = f"""
move 500 400
clip text {TSV}
key cmd-v
wait 600
shot charts
anchor board-chart-line
wait 400
shot line
key cmd-z
key cmd-/
wait 300
shot palette
type mermaid
key enter
wait 600
shot mermaid-example
key cmd-a
type flowchart LR; A-->B; B-->C{{ok?}}
wait 500
shot mermaid
key cmd-enter
wait 500
shot inserted
"""

FRAMED = f"""
click 600 500
wait 200
key f
drag 400 140 1200 420
key escape
move 500 400
clip text {TSV}
key cmd-v
wait 600
anchor board-chart-bar
wait 400
board-state across
key escape
wait 300
shot across
key cmd-z
key cmd-z
key f
drag 60 20 1240 960
key escape
wait 300
move 500 400
clip text {TSV}
key cmd-v
wait 600
anchor board-chart-bar
wait 400
board-state inside
"""


def script(steps):
    s = "resize 1300 1000\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    s += "".join(f"{l}\nwait 120\n" for l in steps.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out.setdefault(m[1].split("+")[0], {}).update(dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2])))
    return out


def run(name, look, steps):
    lib = work / f"source-{name}"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": look, "english": True, "seen_version": "9.9.9"}))
    (work / f"script-{name}.txt").write_text(script(steps))
    out = work / name
    subprocess.run([sys.executable, str(here / "run.py"), str(work / f"script-{name}.txt"), str(lib), str(out)], check=True, timeout=300)
    return out, states((out / "log").read_text(errors="replace"))


def main():
    out, s = run("light", "light", FULL)
    dark, _ = run("dark", "dark", DARK)
    framed, f = run("framed", "light", FRAMED)
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    n = lambda k: int(s[k]["elements"])
    shapes = lambda k: [x.split("/")[0] for x in s[k]["shapes"].strip("[]").split()]
    check(f"⌘V of TSV opens 粘贴图表 ({s['charts'].get('charts')})", s["charts"].get("charts") == "[bar,line,radar,plaintext]" and n("charts") == 0)
    check(f"条形图 puts the chart in ({n('bar')} elements), the dialog closed", n("bar") > 10 and s["bar"]["charts"] == "-")
    check("the chart isn't grouped (as upstream)", s["bar"]["groups"] == "0")
    check("one ⌘Z takes it all away", n("undone") == 0)
    check("⇧⌘V pastes the TSV as text, no dialog", s["plain"]["charts"] == "-" and shapes("plain") == [] and n("plain") == 1)
    check("the palette's Mermaid to Excalidraw... opens the dialog (the example previewed)", s["dialog"]["mermaid"].startswith("elements:"))
    check(f"the typed flowchart previews ({s['preview']['mermaid']})", s["preview"]["mermaid"].startswith("elements:"))
    kinds = sorted(k for k in shapes("inserted") if k != "Arrow")
    check(f"⌘↩ inserts 2 rectangles and a diamond ({shapes('inserted')})", kinds == ["Diamond", "Rectangle", "Rectangle"] and s["inserted"]["mermaid"] == "-")
    check(f"…and 2 arrows bound to them ({s['inserted']['bound']})", sorted(s["inserted"]["bound"].strip("[]").split()) == ["Rectangle>Diamond", "Rectangle>Rectangle"])
    check("one ⌘Z takes the diagram away", n("flow-undone") == 0)
    check(f"a flowchart pasted with ⌘V is converted ({s['pasted-flow']['bound']})", shapes("pasted-flow").count("Rectangle") == 2 and s["pasted-flow"]["bound"] == "[Rectangle>Rectangle]")
    check("Generate › Mermaid to Excalidraw opens the dialog", s["from-menu"]["mermaid"].startswith("elements:") and s["closed"]["mermaid"] == "-")
    nf = lambda k: (int(f[k]["elements"]), int(f[k]["framed"]))
    chart = n("bar")
    check(f"a chart across a frame's edge stays out of it whole (elements, framed: {nf('across')})", nf("across") == (chart + 1, 0))
    check(f"a chart inside a frame goes in whole (framed {nf('inside')[1]} of {chart})", nf("inside")[1] == chart)
    print(framed, "— across: the whole chart drawn over the frame's edge")
    print(out, "— look at charts, bar, mermaid, inserted, extra-tools")
    print(dark, "— the dark look: charts, line, mermaid-example, mermaid, inserted")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
