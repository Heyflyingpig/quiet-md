"""Where a dragged page would open, drawn up to the window's corners (group report, 2026-12-10): the
shade's edge line runs parallel to the window's own rounded corner, as wide there as along the sides,
never cut thin by it (`design::window_radius`, `tabs::drop_shade`). With the sidebar closed, a folder
page's card held by the pane's right edge, then its left, lights the half there; `winshot` takes the
window as the system composes it (its corners see-through). Along each corner's diagonal the line must
be as dark as along the sides (a corner that cut it would leave it fainter or gone), at the same
distance from the window's edge in all four corners.

macOS only. Build with --features devtools (FDL_BIN selects the build); SHOTS_DIR keeps the shots and
`corners.png`, the four corners enlarged.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from PIL import Image

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-window-corners-"))
W, H = 1300, 850
src = work / "src"
(src / ".quiet").mkdir(parents=True)
(src / ".quiet" / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "language": "en", "seen_version": "9.9.9",
                                                            "auto_update": False, "quick_hotkey": False, "sidebar_closed": True}))
(src / "Project").mkdir()
for t in ["Alpha", "Bravo"]:
    (src / "Project" / f"{t}.xml").write_text(f"<title>{t}</title>\n<p>{t} text</p>\n")
hold = lambda x, name: f"dragto {x} 450\nwait 120\ndragto {x} 450\nwait 500\nwinshot {name}\n"
# The page read last (Alpha) opens; its crumb's Project (at 217, 24) shows the folder page with the cards.
script = (f"resize {W} {H}\nwait 300\nmove {W - 10} {H - 10}\nwait 2500\nclick 217 24\nwait 1000\n"
          "downat card:Bravo\nwait 50\ndragby 6 6\nwait 50\ndragby 6 6\nwait 100\n" + hold(W - 15, "right") + hold(15, "left") + "up 650 450\nwait 800\nquit\n")
(work / "s.txt").write_text(script)
out = work / "out"
r = subprocess.run([sys.executable, str(here / "run.py"), str(work / "s.txt"), str(src), str(out)], env=dict(os.environ, FDL_NOBLINK="1"), timeout=180)
assert r.returncode == 0, f"the run failed; see {out / 'log'}"
left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
assert str(out / "lib") not in left, f"still running: {left}"

lum = lambda p: sum(p[:3]) / 3


def corner(name, c):
    """From the corner along its diagonal: steps to the window's first opaque pixel, and the darkest
    pixel in the eight after it (the edge line)."""
    im = Image.open(out / f"{name}.png").convert("RGBA")
    w, h = im.size
    (x0, dx), (y0, dy) = ((0, 1) if c[1] == "l" else (w - 1, -1)), ((0, 1) if c[0] == "t" else (h - 1, -1))
    ray = [im.getpixel((x0 + dx * i, y0 + dy * i)) for i in range(80)]
    first = next(i for i, p in enumerate(ray) if p[3] == 255)
    return first, min(lum(p) for p in ray[first:first + 8])


def side(name):
    """The darkest pixel within 8 of the window's edge, a quarter of the way down."""
    im = Image.open(out / f"{name}.png").convert("RGBA")
    w, h = im.size
    x0, dx = (w - 1, -1) if name == "right" else (0, 1)
    return min(lum(im.getpixel((x0 + dx * i, h // 4))) for i in range(8))


found = {c: corner(n, c) for n, cs in (("right", ("tr", "br")), ("left", ("tl", "bl"))) for c in cs}
line = side("right")
assert abs(side("left") - line) <= 2, f"the line differs from side to side: {side('left')} / {line}; see {out}"
for c, (first, dark) in found.items():
    assert abs(dark - line) <= 3, f"{c}: the line in the corner ({dark}) is not as dark as along the side ({line}): cut by the window's corner; see {out}"
assert len({f for f, _ in found.values()}) == 1, f"the corners are not the same distance in: {found}; see {out}"

S, Z = 72, 7
tiles = []
for name, c in (("left", "tl"), ("right", "tr"), ("left", "bl"), ("right", "br")):
    im = Image.open(out / f"{name}.png").convert("RGBA")
    w, h = im.size
    x, y = (0 if c[1] == "l" else w - S), (0 if c[0] == "t" else h - S)
    t = Image.new("RGBA", (S, S), (40, 44, 52, 255))
    t.alpha_composite(im.crop((x, y, x + S, y + S)))
    tiles.append(t.resize((S * Z, S * Z), Image.NEAREST))
sheet = Image.new("RGB", (2 * S * Z + 20, 2 * S * Z + 20), (128, 128, 128))
for i, t in enumerate(tiles):
    sheet.paste(t, ((i % 2) * (S * Z + 20), (i // 2) * (S * Z + 20)))
sheet.save(out / "corners.png")
if os.environ.get("SHOTS_DIR"):
    d = Path(os.environ["SHOTS_DIR"])
    d.mkdir(parents=True, exist_ok=True)
    for n in ("right.png", "left.png", "corners.png"):
        shutil.copy(out / n, d / n)
print(f"window corners: the edge line as dark in all four corners as along the sides ({found}, side {line}) ({out})")
