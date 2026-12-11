"""Many tabs, one tab per page, and the checked rows put in order (group report, 2026-12-11).

Each case runs in a scratch library, a folder Project with pages in it:

  tabs     36 pages ⌘-clicked open one by one: 37 tabs; the tabs give way together down to their
           icon and close button, then scroll, and "+" stays in the window (shots `many`, without
           the sidebar (a 1500-tall window, every row in view) `bare` next to the traffic lights, `narrow` in a 760-wide window). A page
           a tab already shows, ⌘-clicked again or opened with the row menu's 在新标签页中打开,
           brings that tab forward: still 37 tabs.
  top      批量操作 with Gamma and Epsilon checked, the right-click menu's 移到最前 then 移到最后
  drag     Alpha and Beta checked and Alpha dragged below Epsilon: both go there, in their order

The rows are read as drawn from the `row` step's list (the last step looks for a row that is not
there, so a run ends with exit code 3). Build with `--features devtools`; FDL_BIN selects the build,
PLACE="x y" puts the window there first (the screen's outer edge). Pass case names to run only those.
Requires Pillow.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from PIL import Image

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-tab-overflow-"))
PREFS = json.dumps({"appearance": "light", "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False})
W, H = 1200, 760
TALL = 1500  # all 36 rows in the sidebar
PROBE = "hoverrow __rows__"


def run(name, names, script, probe=True, h=H):
    out = work / name
    lib = out / "lib"
    (lib / ".quiet").mkdir(parents=True)
    (lib / ".quiet" / "preferences.json").write_text(PREFS)
    (lib / "Project").mkdir()
    for t in names:
        (lib / "Project" / f"{t}.xml").write_text(f"<title>{t}</title>\n<p>{t} text</p>\n")
    (out / "home").mkdir()
    place = f"place {os.environ['PLACE']}\n" if os.environ.get("PLACE") else ""
    (out / "s.txt").write_text(place + f"resize {W} {h}\nwait 300\nmove 700 500\nwait 2500\nrow Project\nwait 1500\n" + script + "\n" + (PROBE if probe else "quit") + "\n")
    binary = os.environ.get("FDL_BIN") or str(here.parent.parent / "target" / "release" / "quiet_md")
    env = {"HOME": str(out / "home"), "QUIET_MD_HOME": str(lib), "FDL_SCRIPT": str(out / "s.txt"), "FDL_SHOTS": str(out),
           "PATH": "/usr/bin:/bin", "FDL_NOBLINK": "1"}
    if name == "drag": env["FDL_ANIMATE"] = "1"  # the dropped row lands
    if "TMPDIR" in os.environ: env["TMPDIR"] = os.environ["TMPDIR"]
    code = subprocess.run(binary, env=env, cwd=out, stdout=open(out / "log", "w"), stderr=subprocess.STDOUT, timeout=300).returncode
    log = (out / "log").read_text(errors="replace")
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(lib) not in left, f"still running: {left}"
    if not probe:
        assert code == 0, f"exit {code}: {log[-800:]}"
        return out, log
    seen = re.search(r'titled "__rows__"; shown: (\[.*\])', log)
    assert code == 3 and seen, f"exit {code}: {log[-800:]}"
    return [r for r in json.loads(seen.group(1)) if r in names], log


def ink_near_right(img, k):
    """Whether "+" is drawn at the strip's right end: dark pixels in the last 60pt of the strip."""
    px = img.convert("RGB").load()
    xs = range(img.width - int(60 * k), img.width - int(4 * k))
    return any(sum(px[x, y]) < 3 * 140 for x in xs for y in range(int(8 * k), int(32 * k)))


def case_tabs():
    docs = [f"Doc {i:02d}" for i in range(1, 37)]
    s = "".join(f"mods cmd\nrow {d}\nmods none\nwait 120\n" for d in docs)
    s += f"wait 800\ntabs 37\nmove {W - 20} {TALL - 20}\nwait 900\nshot many\n"
    # a page a tab shows: ⌘-click and 在新标签页中打开 bring that tab forward
    s += "mods cmd\nrow Doc 05\nmods none\nwait 600\ntabs 37\nshowing Doc 05\n"
    s += "rrow Doc 07\nwait 400\nrow Open in New Tab\nwait 600\ntabs 37\nshowing Doc 07\n"
    s += f"key cmd-\\\nwait 900\nmove {W - 20} {TALL - 20}\nwait 600\nshot bare\n"
    s += f"resize 760 {TALL}\nwait 900\nshot narrow\nwait 300"
    out, log = run("tabs", docs, s, probe=False, h=TALL)
    for n in ("many", "bare", "narrow"):
        img = Image.open(out / f"{n}.png")
        k = img.width / (760 if n == "narrow" else W)
        assert ink_near_right(img, k), f"{n}: no \"+\" at the strip's right end"
    print(f"  shots in {out}")


def case_top():
    names = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"]
    before, _ = run("top-before", names, "")
    check = "mods shift\nrow Gamma\nmods none\nwait 300\nrow Epsilon\nwait 300\n"
    top, _ = run("top", names, check + "rrow Gamma\nwait 400\nshot menu\nrow Move to Top\nwait 800\n")
    picked = [n for n in before if n in ("Gamma", "Epsilon")]
    assert top == picked + [n for n in before if n not in picked], (before, top)
    bottom, _ = run("bottom", names, check + "rrow Gamma\nwait 400\nrow Move to Bottom\nwait 800\n")
    assert bottom == [n for n in before if n not in picked] + picked, (before, bottom)


def case_drag():
    names = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon"]
    pick = "mods shift\nrow Alpha\nmods none\nwait 300\nrow Beta\nwait 300\n"
    # where the rows are in 批量操作 (its header pushes them down)
    before, log = run("drag-before", names, pick + "".join(f"hoverrow {n}\n" for n in names))
    at = {m.group(1): (float(m.group(2)), float(m.group(3))) for m in re.finditer(r'devtools: hoverrow "(\w+)" at ([\d.]+) ([\d.]+)', log)}
    (ax, ay), (_, ey) = at["Alpha"], at["Epsilon"]
    steps = "".join(f"dragto {ax} {ay + (ey + 14 - ay) * i / 10:.0f}\nwait 30\n" for i in range(1, 11))
    rows, _ = run("drag", names, pick + f"down {ax} {ay}\nwait 100\n{steps}wait 300\nup {ax} {ey + 14:.0f}\nwait 900\nshot dropped\n")
    picked = [n for n in before if n in ("Alpha", "Beta")]
    assert rows == [n for n in before if n not in picked] + picked, (before, rows)


CASES = {"tabs": case_tabs, "top": case_top, "drag": case_drag}
for name in sys.argv[1:] or CASES:
    CASES[name]()
    print("ok", name)
print(work)
