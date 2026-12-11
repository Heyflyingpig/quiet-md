"""The tab strip's look and its sideways scroll (docs/design/tabs-and-splits.md, 标签栏), in a
scratch library, light and dark.

The tab in front is one surface with the page: rounded at the top and flaring out at its foot by an
inward arc either side (Chrome's). The script keeps a zoomed crop of each foot (`flare-<look>.png`).
The page header's "+" opens the 新建 menu with 新标签页 first, which opens a tab. Then 30 tabs: the strip is exactly as tall as with 2 (the page under it pixel for pixel the same),
⇧ + wheel and a sideways (trackpad) wheel scroll the tabs, and a new tab opened while they are
scrolled away is brought fully into view.

Build with `--features devtools`. FDL_BIN selects another build; SHOTS_DIR keeps the screenshots.
Requires Pillow.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from PIL import Image, ImageChops

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-tabstrip-"))
W, H = 1200, 760
STRIP_H = 36
X = 700  # a point over the strip's tabs (right of the sidebar)


def library(look):
    src = work / f"source-{look}"
    (src / "docs").mkdir(parents=True)
    ids = [f"aaaaaaaa-0000-0000-0000-{i:012d}" for i in (1, 2)]
    (src / "index.json").write_text(json.dumps({d: {"created": i, "modified": i, "opened": i} for i, d in enumerate(ids, 1)}))
    (src / "preferences.json").write_text(json.dumps({
        "theme": "craft", "appearance": look, "english": True, "seen_version": "9.9.9",
        "auto_update": False, "quick_hotkey": False, "remote_images": False,
    }))
    for d, t in zip(ids, ("Alpha", "Bravo")):
        (src / "docs" / (d + ".xml")).write_text(f"<title>{t}</title>\n<p>BODY {t.upper()}</p>\n")
    return src


def steps(look):
    s = [f"resize {W} {H}", "wait 1500", f"move {W - 20} {H - 20}", "row Alpha", "wait 600",
         "key cmd-t", "wait 400", "row Bravo", "wait 600", f"move {W - 20} {H - 20}", "wait 900", f"shot two-{look}",
         # the pointer on Alpha, the tab behind: its field lights in the strip's middle
         "move 330 20", "wait 400", f"shot hover-{look}", f"move {W - 20} {H - 20}", "wait 300",
         # the page header's "+": the 新建 menu, 新标签页 first
         "anchor doc-new", "wait 500", f"move {W - 20} {H - 20}", "wait 300", f"shot menu-{look}"]
    if look == "dark":
        s += ["key escape", "wait 300"] + ["key cmd-t\nwait 120"] * 28 + [f"move {X} 20", "wait 600", "shot bar-dark"]
        return "\n".join(s + ["quit"]) + "\n"
    # its 新标签页 opens a tab (closed again)
    s += ["row New Tab", "wait 600", "showing lib", "key cmd-w", "wait 400", "showing Bravo"]
    s += ["key cmd-1", "wait 400", "key cmd-t", "wait 400", f"move {W - 20} {H - 20}", "wait 900", "shot two-new"]
    s += ["key cmd-t\nwait 120"] * 28
    s += ["wait 900", "shot thirty"]
    # ⇧ + a wheel turned up: toward the first tab
    s += ["mods shift", f"wheel {X} 20 -400", "mods none", "wait 300", f"move {W - 20} {H - 20}", "wait 1200", "shot shift-wheel"]
    # a trackpad's sideways swipe: toward the last tab
    s += [f"wheel {X} 20 0 150", "wait 300", f"move {W - 20} {H - 20}", "wait 1200", "shot sideways"]
    # the pointer over the tabs: the overlay scrollbar shows on the strip's foot
    s += [f"move {X} 20", "wait 400", "shot bar"]
    # scrolled to the start, then a new tab: brought fully into view at the end
    s += ["mods shift", f"wheel {X} 20 -5000", "mods none", f"move {W - 20} {H - 20}", "wait 1200", "shot start",
          "key cmd-t", "wait 600", f"move {W - 20} {H - 20}", "wait 1200", "shot new-visible", "quit"]
    return "\n".join(s) + "\n"


def run(look):
    script = work / f"{look}.txt"
    script.write_text(steps(look))
    out = work / look
    subprocess.run([sys.executable, str(here / "run.py"), str(script), str(library(look)), str(out)],
                   env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=300)
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"
    return out


def strip_rows(img, k):
    """Rows from the top whose colour, at the window's right edge past "+", is the strip's."""
    px = img.convert("RGB").load()
    x = img.width - int(3 * k)
    top = px[x, int(2 * k)]
    n = 0
    while n < img.height and px[x, n] == top:
        n += 1
    return n


def white_runs(img, k, y_pt):
    """Runs of the page's colour across the strip at height `y_pt` (the tab in front's face, under its title)."""
    rgb = img.convert("RGB")
    px = rgb.load()
    page = px[img.width - int(3 * k), int((STRIP_H + 30) * k)]
    y = int(y_pt * k)
    runs, start = [], None
    for x in range(img.width):
        on = px[x, y] == page
        if on and start is None:
            start = x
        if not on and start is not None:
            runs.append((start, x)); start = None
    if start is not None:
        runs.append((start, img.width))
    return runs


def zoom_flare(img, k, out):
    """The tab in front's two feet, zoomed 6×."""
    runs = [r for r in white_runs(img, k, 32) if r[1] - r[0] > 40 * k and r[0] > 0]
    assert runs, "no tab in front found"
    a, b = runs[0]
    y0, y1 = int(2 * k), int((STRIP_H + 6) * k)
    left = img.crop((a - int(24 * k), y0, a + int(24 * k), y1))
    right = img.crop((b - int(24 * k), y0, b + int(24 * k), y1))
    both = Image.new("RGB", (left.width * 2 + 8, left.height), "magenta")
    both.paste(left, (0, 0)); both.paste(right, (left.width + 8, 0))
    both.resize((both.width * 6, both.height * 6), Image.NEAREST).save(out)


print(f"Artifacts: {work}", flush=True)
light, dark = run("light"), run("dark")
shots = {n: Image.open(light / f"{n}.png") for n in ("two-light", "two-new", "thirty", "shift-wheel", "sideways", "bar", "start", "new-visible")}
shots["two-dark"] = Image.open(dark / "two-dark.png")
k = shots["two-light"].width / W
print(f"scale {k}")
for look, d in (("light", light), ("dark", dark)):
    m = Image.open(d / f"menu-{look}.png")
    m.crop((m.width - int(320 * k), 0, m.width, int(360 * k))).save(work / f"menu-crop-{look}.png")

for look in ("light", "dark"):
    zoom_flare(shots[f"two-{look}"], k, work / f"flare-{look}.png")

# 0. the hover field sits in the strip's middle: as far from its foot as from its top
for look, d in (("light", light), ("dark", dark)):
    im = Image.open(d / f"hover-{look}.png").convert("RGB"); px_ = im.load()
    bg = px_[im.width - int(3 * k), int(2 * k)]
    y = int(8 * k)
    # past the sidebar, into the strip, then the first pixel off the strip's colour: the field's left edge
    x = next(x for x in range(int(200 * k), int(700 * k)) if px_[x, y] == bg)
    x = next(xx for xx in range(x, int(700 * k)) if px_[xx, y] != bg) + int(10 * k)
    rows = [yy for yy in range(0, int(STRIP_H * k)) if px_[x, yy] != bg]
    top, bottom = rows[0], int(STRIP_H * k) - 1 - rows[-1]
    print(f"{look}: hover field {rows[0] / k:.1f}–{(rows[-1] + 1) / k:.1f}pt of {STRIP_H}: {top / k:.1f}pt above, {bottom / k:.1f}pt below")
    assert abs(top - bottom) <= 1, f"hover field off centre: {top}px above, {bottom}px below"
    im.crop((int(250 * k), 0, int(650 * k), int((STRIP_H + 4) * k))).resize((int(400 * k) * 3, int((STRIP_H + 4) * k) * 3), Image.NEAREST).save(work / f"hover-zoom-{look}.png")

# 1. the strip is as tall with 30 tabs, and nothing under it moved
h2, h30 = strip_rows(shots["two-new"], k), strip_rows(shots["thirty"], k)
assert h2 == h30 == round(STRIP_H * k), f"strip height: 2 tabs {h2}px, 30 tabs {h30}px"
below = (0, int((STRIP_H + 1) * k), shots["thirty"].width, shots["thirty"].height)
d = ImageChops.difference(shots["two-new"].convert("RGB").crop(below), shots["thirty"].convert("RGB").crop(below)).getbbox()
assert d is None, f"the page under the strip moved: {d}"
print(f"ok: strip {h2}px with 2 and 30 tabs; page under it unchanged")

# 2. ⇧ + wheel and a sideways swipe scroll the tabs
band = lambda im: im.convert("RGB").crop((0, 0, im.width, int(STRIP_H * k)))
assert ImageChops.difference(band(shots["thirty"]), band(shots["shift-wheel"])).getbbox(), "⇧ + wheel did not scroll the tabs"
assert ImageChops.difference(band(shots["shift-wheel"]), band(shots["sideways"])).getbbox(), "a sideways swipe did not scroll the tabs"
print("ok: ⇧ + wheel and a sideways swipe scroll")

# 3. the new tab, opened with the tabs scrolled to the start, is whole in view
runs = [r for r in white_runs(shots["new-visible"], k, 32) if r[0] > 0]
assert any(b - a >= (80 - 24 - 2) * k for a, b in runs), f"the new tab is not whole in view: {runs}"
assert ImageChops.difference(band(shots["start"]), band(shots["new-visible"])).getbbox(), "the strip did not scroll to the new tab"
print("ok: the new tab is brought into view")

keep = os.environ.get("SHOTS_DIR")
if keep:
    Path(keep).mkdir(parents=True, exist_ok=True)
    for p in list(light.glob("*.png")) + list(dark.glob("*.png")) + list(work.glob("flare-*.png")) + list(work.glob("menu-crop-*.png")) + list(work.glob("hover-zoom-*.png")):
        shutil.copy(p, Path(keep) / p.name)
print(f"ok: tab strip; see {work}")
