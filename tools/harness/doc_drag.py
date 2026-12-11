"""A page dragged out of the sidebar (or a folder page) onto the pages (docs/design/tabs-and-splits.md,
从列表拖到页面), in a temporary library (Project/{Alpha, Bravo, Charlie, Notes.md, Trip.excalidraw, Box/}):

  right / left / top / bottom   a sidebar row let go by a pane's edge: the pane splits there, the
                                row's page in the new half (the layout written to settings.json)
  center   let go in the page's middle: a tab of its own in that pane, in front; the page that was
           there keeps its words (nothing is written into it: the drop used to do nothing there)
  strip    let go on the tab strip before the first tab: a tab there, in that place
  kinds    a Markdown file and a board open the same way
  folder   a row dropped on a folder's row in the sidebar still moves it inside, opening nothing
  card     a folder page's card let go by the pane's right edge splits it; in the page's middle it
           stays the page's own (it went back, opening nothing)

Pass case names to run only those. Build with --release --features devtools. Screenshots are left
in the printed folder (SHOTS_DIR keeps them).
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-doc-drag-")
W, H = 1300, 850
PREFS = {"appearance": "light", "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}


def library(root, look="light"):
    (root / ".quiet").mkdir(parents=True)
    (root / ".quiet" / "preferences.json").write_text(json.dumps(dict(PREFS, appearance=look)))
    (root / "Project" / "Box").mkdir(parents=True)
    for t in ["Alpha", "Bravo", "Charlie"]:
        (root / "Project" / f"{t}.xml").write_text(f"<title>{t}</title>\n<p>{t} text</p>\n")
    (root / "Project" / "Box" / "Inner.xml").write_text("<title>Inner</title>\n<p>inner</p>\n")
    (root / "Project" / "Notes.md").write_text("# Notes\n\nSome notes.\n")
    (root / "Project" / "Trip.excalidraw").write_text(json.dumps({"type": "excalidraw", "version": 2, "elements": [], "appState": {}}))
    return root


def run(name, script, look="light"):
    out = work / name
    (work / f"{name}.txt").write_text(f"resize {W} {H}\nwait 300\nmove {W - 10} {H - 10}\nwait 2500\n" + script)
    r = subprocess.run([sys.executable, str(here / "run.py"), str(work / f"{name}.txt"), str(library(work / f"src-{name}", look)), str(out)],
                       env=dict(os.environ, FDL_NOBLINK="1"), timeout=180)
    log = (out / "log").read_text(errors="replace") if (out / "log").exists() else ""
    assert r.returncode == 0, log[-1200:]
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"
    return out / "lib", log


def drag(src, x, y, shot):
    """Lift `src` (a sidebar row, or `card:<title>`) and let go at window point (x, y)."""
    return (f"downat {src}\nwait 50\ndragby 6 6\nwait 50\ndragby 6 6\nwait 100\ndragto {x} {y}\nwait 120\ndragto {x} {y}\nwait 400\n"
            f"shot {shot}\nup {x} {y}\nwait 1200\n")


def titles(lib):
    """Each meta id's title (its file's stem)."""
    out = {}
    for f in (lib / ".quiet" / "meta").rglob("*.json"):
        if f.name == "device.json": continue
        for id, item in json.loads(f.read_text()).get("items", {}).items():
            p = item.get("path", [None])[0]
            if p: out[id] = Path(p.rstrip("/")).stem
    return out


def layout(lib):
    s = next((p for p in lib.rglob("settings.json")), None)
    tabs = json.loads(s.read_text()).get("tabs") if s else None
    names = titles(lib)
    def name(t):
        t = t.get("target")
        return names.get(t, t) if t else None
    def walk(n):
        if n is None: return None
        if n["kind"] == "pane": return [name(t) for t in n["tabs"]]
        return {"axis": n["axis"], "a": walk(n["a"]), "b": walk(n["b"])}
    return walk(tabs)


OPEN_A = "row Alpha\nwait 700\nshowing Alpha\n"
SPOTS = {"right": (W - 30, 450), "left": (300, 450), "top": (780, 80), "bottom": (780, H - 30)}


def edge(side):
    lib, _ = run(side, OPEN_A + drag("Bravo", *SPOTS[side], f"{side}-held") + f"showing Bravo\nshot {side}\n")
    l = layout(lib)
    axis = "row" if side in ("left", "right") else "column"
    new_first = side in ("left", "top")
    assert isinstance(l, dict) and l["axis"] == axis, l
    assert (l["a"], l["b"]) == ((["Bravo"], ["Alpha"]) if new_first else (["Alpha"], ["Bravo"])), l
    print(f"ok: {side}: {l}")


def center():
    lib, _ = run("center", OPEN_A + drag("Bravo", 780, 450, "center-held") + "showing Bravo\nshot center\n")
    assert layout(lib) == ["Alpha", "Bravo"], layout(lib)
    assert (lib / "Project" / "Alpha.xml").read_text() == "<title>Alpha</title>\n<p>Alpha text</p>\n", (lib / "Project" / "Alpha.xml").read_text()
    print("ok: center: a tab of its own; Alpha untouched")


def strip():
    lib, _ = run("strip", OPEN_A + drag("Bravo", 780, 450, "strip-0") + drag("Charlie", 300, 20, "strip-held") + "showing Charlie\nshot strip\n")
    assert layout(lib) == ["Charlie", "Alpha", "Bravo"], layout(lib)
    print("ok: strip: Charlie before Alpha")


def kinds():
    lib, _ = run("kinds", OPEN_A + drag("Notes", 780, 450, "kinds-md") + "showing Notes\n" + drag("Trip", W - 30, 450, "kinds-board") + "shot kinds\n")
    l = layout(lib)
    assert isinstance(l, dict) and l["a"] == ["Alpha", "Notes"] and l["b"] == ["Trip"], l
    print(f"ok: kinds: {l}")


def folder():
    lib, log = run("folder", OPEN_A + drag("Bravo", 0, 0, "unused").replace("dragto 0 0", "dragat Box 0.5 0.5").replace("up 0 0", "upat Box 0.5 0.5") + "shot folder\n")
    assert (lib / "Project" / "Box" / "Bravo.xml").is_file(), sorted(str(p.relative_to(lib)) for p in (lib / "Project").rglob("*"))
    assert layout(lib) in (None, ["Alpha"]), layout(lib)
    print("ok: folder: moved inside, no tab")


def card():
    s = "row Project\nwait 800\n" + drag("card:Charlie", W - 20, 450, "card-held") + "showing Charlie\nshot card\n"
    lib, _ = run("card", s)
    l = layout(lib)
    assert isinstance(l, dict) and l["axis"] == "row" and l["b"] == ["Charlie"], l
    # in the page's middle the card stays the page's: nothing opens
    lib2, _ = run("card-middle", "row Project\nwait 800\n" + drag("card:Charlie", 760, 480, "card-middle-held") + "shot card-middle\n")
    assert layout(lib2) in (None, ["Project"]), layout(lib2)
    print(f"ok: card: {l}")


def looks():
    """The shade held by an edge and the bar on a strip, in the dark look (the light ones come from the cases)."""
    run("dark", OPEN_A + drag("Bravo", 780, 450, "dark-0") + "downat Charlie\nwait 50\ndragby 6 6\nwait 50\ndragby 6 6\nwait 100\n"
        f"dragto {W - 30} 450\nwait 120\ndragto {W - 30} 450\nwait 400\nshot dark-edge-held\ndragto 300 20\nwait 120\ndragto 300 20\nwait 400\nshot dark-strip-held\nup 300 20\nwait 800\n", "dark")
    print("ok: dark shots")


CASES = {"right": lambda: edge("right"), "left": lambda: edge("left"), "top": lambda: edge("top"), "bottom": lambda: edge("bottom"),
         "center": center, "strip": strip, "kinds": kinds, "folder": folder, "card": card, "dark": looks}
print(f"Artifacts: {work}", flush=True)
for name in (sys.argv[1:] or CASES):
    CASES[name]()
keep = os.environ.get("SHOTS_DIR")
if keep:
    Path(keep).mkdir(parents=True, exist_ok=True)
    for p in work.glob("*/*.png"):
        shutil.copy(p, Path(keep) / f"{p.parent.name}-{p.name}")
print(f"ok: doc drag; see {work}")
