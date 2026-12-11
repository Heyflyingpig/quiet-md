"""Tabs and split panes in one window (docs/design/tabs-and-splits.md), in a scratch library.

First run: Alpha opens; ⌘T makes a second tab, where Bravo opens; ⌘1 / ⌘2 switch; a ⌘-click on
Charlie's row opens it in a tab behind (Bravo stays in front) and ⌘9 brings it forward; ⌘W closes
it and ⇧⌘T brings it back; 在右侧打开 on Bravo opens it in a pane to the right, the same page in
both panes, and what is typed in one shows in the other and is saved once. A click in the left pane
brings it forward. Second run on what the first left: the tabs and the panes come back.

Build with `--features devtools`. FDL_BIN selects another build.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-tabs-")
W, H = 1400, 850

A, B, C = ("aaaaaaaa-0000-0000-0000-000000000001",
           "aaaaaaaa-0000-0000-0000-000000000002",
           "aaaaaaaa-0000-0000-0000-000000000003")

source = work / "source"
(source / "docs").mkdir(parents=True)
(source / "index.json").write_text(json.dumps({
    A: {"created": 1, "modified": 1, "opened": 1},
    B: {"created": 2, "modified": 2, "opened": 2},
    C: {"created": 3, "modified": 3, "opened": 3},
}))
(source / "preferences.json").write_text(json.dumps({
    "theme": "craft", "appearance": "light", "english": True, "seen_version": "0.1.10",
    "auto_update": False, "quick_hotkey": False, "remote_images": False,
}))
(source / "docs" / (A + ".xml")).write_text("<title>Alpha</title>\n<p>BODY ALPHA</p>\n")
(source / "docs" / (B + ".xml")).write_text("<title>Bravo</title>\n<p>BODY BRAVO</p>\n")
(source / "docs" / (C + ".xml")).write_text("<title>Charlie</title>\n<p>BODY CHARLIE</p>\n")

first = f"""resize {W} {H}
wait 1500
move 1350 820
row Alpha
wait 700
showing Alpha
shot one-tab
key cmd-t
wait 600
shot new-tab
row Bravo
wait 700
showing Bravo
key cmd-1
wait 500
showing Alpha
key cmd-2
wait 500
showing Bravo
mods cmd
row Charlie
mods none
wait 600
showing Bravo
shot behind
key cmd-9
wait 500
showing Charlie
key cmd-w
wait 500
showing Bravo
key cmd-shift-t
wait 600
showing Charlie
key cmd-2
wait 500
showing Bravo
rrow Bravo
wait 500
row Open to the Side
wait 900
showing Bravo
shot split
type TYPED-HERE
wait 400
shot typed
wait 2500
click 520 400
wait 500
shot left-front
quit
"""


def run(name, steps, lib):
    script = work / f"{name}.txt"
    script.write_text(steps)
    out = work / name
    subprocess.run([sys.executable, str(here / "run.py"), str(script), str(lib), str(out)],
                   env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=180)
    left = subprocess.run(["pgrep", "-fl", "quiet_md"], capture_output=True, text=True).stdout
    assert str(out / "lib") not in left, f"still running: {left}"
    return out


print(f"Artifacts: {work}", flush=True)
r1 = run("first", first, source)
lib = r1 / "lib"
saved = [p for p in lib.rglob("*") if p.is_file() and "TYPED-HERE" in p.read_text(errors="ignore")]
assert saved, "the typed words were not saved"
settings = json.loads((lib / "settings.json").read_text()) if (lib / "settings.json").exists() else \
    json.loads(next(lib.rglob("settings.json")).read_text())
tabs = settings.get("tabs")
assert tabs and tabs.get("kind") == "split", f"layout not written: {tabs}"
print("written:", json.dumps(tabs))

second = f"""resize {W} {H}
wait 2000
move 1350 820
shot restored
quit
"""
r2 = run("second", second, lib)
print(f"ok: tabs and panes; see {r1} and {r2}")
