"""The insert menus as a list or tiled (编辑 › 插入菜单样式, 2026-12-11), in a scratch library.

With 平铺, "/" on an empty line and the "+" left of a block lay every block out in columns by family
(`menus::TILES`), each with its Markdown or shortcut in grey; with 列表 (the default) they are the lists
they always were. Shots of both menus both ways, light and dark (`<slash|plus>-<tiles|list>-<look>.png`),
and of the tiles' fallbacks: a letter typed after "/" gives the filtered list (`filtered.png`), a window
too narrow for three columns the list (`narrow.png`).
Keys: in "/" ↓ ↓ in the first column (一级 to 三级标题), → to the next column's same row (任务), Enter
inserts it; in the "+" opened by a click ↓ takes the first tile (一级标题), → the next column's (无序列表),
Enter inserts it.

Build with --features devtools (FDL_BIN selects the build). SHOTS_DIR keeps the screenshots.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-insert-tiles-"))
W, H = 1300, 850
PREFS = {"english": False, "language": "zh", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}
# At 1300 wide: "first line" at y 186, the empty line under it at 220, its "+" at 360,220.
SLASH = "type /\nwait 400\n"
PLUS = "move 650 220\nwait 300\nmove 360 220\nwait 200\nclick 360 220\nwait 500\n"


def run(name, opener, steps, look="light", tiles=True, w=W):
    source = work / f"src-{name}"
    (source / ".quiet").mkdir(parents=True)
    (source / ".quiet" / "preferences.json").write_text(json.dumps(dict(PREFS, appearance=look, insert_menu="tiles" if tiles else "")))
    (source / "Start.xml").write_text("<title>Start</title>\n<p>first line</p>\n")
    script = work / f"{name}.txt"
    script.write_text(f"resize {w} {H}\nwait 300\nmove {w - 10} {H - 10}\nwait 3000\nrow Start\nwait 800\n"
                      f"click {w // 2} 186\nkey end\nkey enter\nwait 300\n" + opener + steps + "quit\n")
    out = work / name
    r = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)], env=dict(os.environ, FDL_NOBLINK="1"), timeout=180)
    assert r.returncode == 0, f"the run failed; see {out / 'log'}"
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"
    return out


shots = []
for look in ("light", "dark"):
    for menu, opener in (("slash", SLASH), ("plus", PLUS)):
        for tiles in (True, False):
            name = f"{menu}-{'tiles' if tiles else 'list'}-{look}"
            shots.append(run(name, opener, f"shot {name}\nkey escape\n", look, tiles) / f"{name}.png")
shots.append(run("filtered", SLASH, "type ta\nwait 300\nshot filtered\nkey escape\n") / "filtered.png")
shots.append(run("narrow", SLASH, "shot narrow\nkey escape\n", w=760) / "narrow.png")
keys = run("keys", SLASH, "key down\nkey down\nkey right\nwait 200\nshot keys\nkey enter\nwait 1500\n")
xml = (keys / "lib" / "Start.xml").read_text()
assert "<checkbox" in xml and "<p>/" not in xml, f"↓ ↓ → Enter should insert 任务: {xml!r}; see {keys}"
plus = run("plus-keys", PLUS, "key down\nkey right\nwait 200\nshot plus-keys\nkey enter\nwait 1500\n")
xml = (plus / "lib" / "Start.xml").read_text()
assert "<ul" in xml, f"in the \"+\" ↓ → Enter should insert 无序列表: {xml!r}; see {plus}"
if os.environ.get("SHOTS_DIR"):
    d = Path(os.environ["SHOTS_DIR"])
    d.mkdir(parents=True, exist_ok=True)
    for s in shots + [keys / "keys.png", plus / "plus-keys.png"]:
        shutil.copy(s, d / s.name)
print(f"insert tiles: shots taken, keys insert 任务 and 无序列表 ({work})")
