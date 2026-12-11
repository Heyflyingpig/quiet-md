"""The editor fixes of the night of 2026-12-11, in a scratch library: blocks dragged beside one (#569),
colours of one's own (#606), colours and sizes kept in a paste (#607) and sections dragged in the
outline (#582).

- 分栏: 乙's handle dragged onto 甲's right edge shows the line (`beside`) and makes a row of 甲 and 乙.
- 取色: 颜色 in 丙's block menu, "+" under 字体颜色, `#ff00aa` and Enter colours its text; "+" under
  背景颜色, `3370ff`, fills the block; the panel then shows both in 最近使用 (`custom`).
- 粘贴: HTML with a palette red, a magenta, a page grey, a 32px title and 15px body text comes in
  with `red` and `#ff00aa`, no grey, the title a heading 1.
- 大纲: B dragged in the outline to the top of A moves B's body and subsection before A; then C
  dragged to the middle of B goes inside it a level deeper (`outline`).

Each case runs twice: once to read where things are drawn (`bounds`), then to act there.
Build with --release --features devtools (FDL_BIN selects the build). Needs Pillow. SHOTS_DIR keeps the screenshots.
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
work = Path(tempfile.mkdtemp(prefix="quiet-night-1211-"))
W, H = 1280, 800
PREFS = {"english": False, "language": "zh", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}
OPEN = f"resize {W} {H}\nwait 300\nmove {W - 10} {H - 10}\nwait 2500\n"
shots = []


def run(name, files, steps, prefs=None):
    source = work / f"src-{name}"
    (source / ".quiet").mkdir(parents=True, exist_ok=True)
    (source / ".quiet" / "preferences.json").write_text(json.dumps(dict(PREFS, **(prefs or {}))))
    for f, text in files.items():
        (source / f).write_text(text)
    script = work / f"{name}.txt"
    script.write_text(OPEN + steps + "\nwait 1500\nquit\n")
    out = work / name
    r = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)], env=dict(os.environ, FDL_NOBLINK="1"), timeout=240)
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"
    assert r.returncode == 0, f"the run {name} failed; see {out / 'log'}"
    return out


def bounds(out, name):
    m = re.search(r'devtools: bounds "' + re.escape(name) + r'" ([\d.]+) ([\d.]+) ([\d.]+) ([\d.]+)', (out / "log").read_text())
    assert m, f"{name} not drawn; see {out / 'log'}"
    return [float(v) for v in m.groups()]


def flat(out, f):
    return "".join(l.strip() for l in (out / "lib" / f).read_text().splitlines())


# ---- 分栏 (#569)
doc = {"分栏.xml": "<title>分栏</title>\n<p>甲段的文字</p>\n<p>乙段的文字</p>\n<p>丙段的文字</p>\n"}
probe = run("beside-probe", doc, "row 分栏\nwait 1200\nbounds block 甲段的文字\nbounds block 乙段的文字\n")
ax, ay, aw, ah = bounds(probe, "block 甲段的文字")
bx, by, bw, bh = bounds(probe, "block 乙段的文字")
hand = f"move {bx + 20:.0f} {by + bh / 2:.0f}\nwait 400\nbounds block-handle\nmoveat block-handle\nwait 200\ndownat block-handle\n"
to_x, to_y = ax + aw - 8, ay + ah / 2
path = "".join(f"dragto {bx + (to_x - bx) * t / 6:.0f} {by + (to_y - by) * t / 6:.0f}\nwait 60\n" for t in range(1, 7))
out = run("beside", doc, "row 分栏\nwait 1200\n" + hand + path + "wait 300\nshot beside\n" + f"up {to_x:.0f} {to_y:.0f}\nwait 600\nshot beside-after\nkey cmd-s\n")
shots += [out / "beside.png", out / "beside-after.png"]
from PIL import Image
im = Image.open(out / "beside.png").convert("RGB")
k = im.width // W
blue = sum(1 for xx in range(int(ax + aw - 30) * k, int(ax + aw + 30) * k) for yy in range(int(ay) * k, int(ay + ah) * k)
           if (lambda p: p[2] > 200 and p[0] < 90 and p[1] < 150)(im.getpixel((xx, yy))))
assert blue > 20 * k * k, f"the line beside 甲 is hidden ({blue} blue points): {out / 'beside.png'}"
x = flat(out, "分栏.xml")
assert re.search(r"<grid><column[^>]*><p>甲段的文字</p></column><column[^>]*><p>乙段的文字</p></column></grid><p>丙段的文字</p>", x), f"no row of 甲 and 乙: {x}; see {out}"
print("分栏: 乙 dropped on 甲's right edge makes a row of two")

# ---- 取色 (#606)
doc = {"取色.xml": "<title>取色</title>\n<p>丙段的文字要上色</p>\n<p>结尾</p>\n"}
probe = run("color-probe", doc, "row 取色\nwait 1200\nbounds block 丙段的文字要上色\n")
cx_, cy_, cw, ch = bounds(probe, "block 丙段的文字要上色")
menu = f"move {cx_ + 20:.0f} {cy_ + ch / 2:.0f}\nwait 400\nclickat block-handle\nwait 500\nhoverrow 颜色\nwait 500\n"
out = run("color", doc, "row 取色\nwait 1200\n" + menu + "clickat color-custom-text\nwait 400\nshot picker\ntype #ff00aa\nkey enter\nwait 400\n"
          + "clickat color-custom-bg\nwait 300\ntype 3370ff\nkey enter\nwait 400\nshot custom\nkey escape\nwait 300\nkey escape\nkey cmd-s\n")
shots += [out / "picker.png", out / "custom.png"]
x = flat(out, "取色.xml")
assert 'text-color="#ff00aa"' in x, f"text not coloured #ff00aa: {x}; see {out}"
assert 'background-color="#3370ff"' in x, f"block not filled #3370ff: {x}; see {out}"
prefs = json.loads((out / "lib" / ".quiet" / "preferences.json").read_text()) if (out / "lib" / ".quiet" / "preferences.json").exists() else {}
print(f"取色: text #ff00aa, fill #3370ff; remembered {prefs.get('custom_colors')}")

# ---- 粘贴 (#607)
body = "正文的字。" * 30
html = work / "paste.html"
html.write_text(f'<p style="font-size: 32px">大标题</p><section style="font-size: 15px"><p><span style="color: rgb(216, 57, 49)">红字</span>'
                f'<span style="color: #FF00AA">品红</span><span style="color: #333">灰字</span></p><p>{body}</p></section>')
doc = {"粘贴.xml": "<title>粘贴</title>\n<p>开头</p>\n"}
probe = run("paste-probe", doc, "row 粘贴\nwait 1200\nbounds block 开头\n")
px_, py_, pw, ph = bounds(probe, "block 开头")
out = run("paste", doc, f"row 粘贴\nwait 1200\nclick {px_ + 30:.0f} {py_ + ph / 2:.0f}\nkey end\nkey enter\nclip html {html}\nkey cmd-v\nwait 600\nshot paste\nkey cmd-s\n")
shots.append(out / "paste.png")
x = flat(out, "粘贴.xml")
assert "<h1>大标题</h1>" in x, f"the 32px title isn't a heading 1: {x}; see {out}"
assert '<span text-color="red">红字</span>' in x and '<span text-color="#ff00aa">品红</span>' in x, f"colours lost: {x}; see {out}"
assert "灰字" in x and 'text-color="#333' not in x, f"the page grey came along: {x}; see {out}"
print("粘贴: red by name, magenta as it is, grey left, the 32px title a heading 1")

# ---- 大纲 (#582)
src = "<title>大纲</title>\n<h1>A</h1>\n<p>a 段</p>\n<h1>B</h1>\n<p>b 段</p>\n<h2>B1</h2>\n<p>b1 段</p>\n<h1>C</h1>\n<p>c 段</p>\n"
doc = {"大纲.xml": src}
HOVER = "click 306 124\nwait 800\nmove 900 700\nwait 300\n"  # the outline's 展开目录: pinned open
probe = run("outline-probe", doc, "row 大纲\nwait 1500\n" + HOVER + "shot outline-probe\nbounds cat A\nbounds cat B\nbounds cat C\n")
shots.append(probe / "outline-probe.png")
a = bounds(probe, "cat A")
b = bounds(probe, "cat B")


def drag(frm, to, fy):
    fx0, fy0 = frm[0] + 40, frm[1] + 10
    tx, ty = to[0] + 40, to[1] + to[3] * fy
    steps = f"move {fx0:.0f} {fy0:.0f}\nwait 300\ndown {fx0:.0f} {fy0:.0f}\n"
    steps += "".join(f"dragto {fx0 + (tx - fx0) * t / 6:.0f} {fy0 + (ty - fy0) * t / 6:.0f}\nwait 60\n" for t in range(1, 7))
    return steps, f"up {tx:.0f} {ty:.0f}\nwait 600\n"


go, let_go = drag(b, a, 0.1)
out = run("outline", doc, "row 大纲\nwait 1500\n" + HOVER + go + "wait 200\nshot outline-before\n" + let_go + "shot outline-moved\nkey cmd-s\n")
shots += [out / "outline-before.png", out / "outline-moved.png"]
x = flat(out, "大纲.xml")
assert "<h1>B</h1><p>b 段</p><h2>B1</h2><p>b1 段</p><h1>A</h1><p>a 段</p><h1>C</h1>" in x, f"B's section didn't move before A: {x}; see {out}"
c = bounds(probe, "cat C")
go, let_go = drag(c, b, 0.4)
out = run("outline-inside", doc, "row 大纲\nwait 1500\n" + HOVER + go + "wait 200\nshot outline-inside\n" + let_go + "key cmd-s\n")
shots.append(out / "outline-inside.png")
x = flat(out, "大纲.xml")
assert "<h2>C</h2><p>c 段</p>" in x, f"C didn't go inside B a level deeper: {x}; see {out}"
print("大纲: B's section moved before A; C inside B as h2")

if os.environ.get("SHOTS_DIR"):
    d = Path(os.environ["SHOTS_DIR"])
    d.mkdir(parents=True, exist_ok=True)
    for s in shots:
        shutil.copy(s, d / s.name)
print(f"night 1211: all passed ({work})")
