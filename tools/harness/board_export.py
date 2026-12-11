"""Boards leaving and entering the library, board-parity blocks P4 / P5
(docs/design/board-parity.md), in a disposable library, read back from `board-state` log
lines, the files written and screenshots:

- A rectangle drawn. ⇧⌘E opens Export image: a preview, the name, the run's choices.
  Dark mode changes the choices; PNG and SVG with picked paths write a PNG and an SVG;
  Embed scene puts the scene in the SVG; Esc closes the dialog.
- ⇧⌘S with a picked path writes the official `.excalidraw` JSON.
- excalidraw.com's clipboard JSON with a PNG data URL pasted: the element goes in and its
  picture is stored in `.assets` (no data URL left in the board).
- ⌘' (grid) alone changes the board: the board's file keeps `gridModeEnabled`.
- Main menu › Open with a picked `.excalidraw` (the excalidraw.com fixture) asks first; Load
  from file replaces the board: its 8 elements, background, grid and locked group.
- Shot: the dialog (light, dark preview), the confirmation.

Build with --release --features devtools, then run this file (FDL_BIN selects another build).
Screenshots stay in the work folder printed at the end (or BOARD_EXPORT_OUT).
"""
import base64
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

here = Path(__file__).resolve().parent
repo = here.parent.parent
work = Path(os.environ.get("BOARD_EXPORT_OUT") or tempfile.mkdtemp(prefix="quiet-board-export-"))
work.mkdir(parents=True, exist_ok=True)
fixture = repo / "crates/core/tests/fixtures/board/excalidraw-com.excalidraw"
png, svg, embedded, scene, clip = (work / n for n in ("out.png", "out.svg", "embedded.svg", "scene.excalidraw", "clip.json"))


def tiny_png(w=8, h=8):
    raw = b"".join(b"\x00" + b"\xe0\x31\x31" * w for _ in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


CLIP = {"type": "excalidraw/clipboard", "elements": [{"id": "pic", "type": "image", "x": 0, "y": 0, "width": 80, "height": 80, "fileId": "f1", "status": "saved", "scale": [1, 1]}],
        "files": {"f1": {"id": "f1", "mimeType": "image/png", "dataURL": "data:image/png;base64," + base64.b64encode(tiny_png()).decode(), "created": 1}}}

# Board coordinates (`origin board`).
STEPS = f"""
key r
drag 400 300 520 380
board-state made
key cmd-shift-e
wait 1500
board-state dialog
shot dialog
anchor board-export-dark
wait 300
wait 900
board-state dark
shot dark
pick {png}
anchor board-export-png
wait 1500
pick {svg}
anchor board-export-svg
wait 1000
anchor board-export-embed
wait 300
pick {embedded}
anchor board-export-svg
wait 1000
board-state embed
key escape
wait 400
board-state closed
pick {scene}
key cmd-shift-s
wait 1000
clip text {clip}
click 300 650
wait 200
key cmd-v
wait 1200
board-state pasted
key cmd-'
wait 1500
board-state grid
pick {fixture}
anchor board-main-menu
wait 300
row Open
wait 800
board-state confirm
shot confirm
anchor board-load-confirm
wait 1200
board-state loaded
shot loaded
"""


def script(steps):
    s = "resize 1100 800\nwait 500\nmove 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow Board\nwait 1200\nkey cmd-\\\nwait 600\norigin board\n"
    s += "".join(f"{l}\nwait 120\n" for l in steps.strip().split("\n"))
    return s + "quit\n"


def states(log):
    out = {}
    for m in re.finditer(r"devtools: board-state (\S+) (.*)", log):
        out[m[1]] = dict(re.findall(r"(\w+)=(\[[^\]]*\]|\S+)", m[2]))
    return out


def main():
    lib = work / "source"
    shutil.rmtree(lib, ignore_errors=True)
    shutil.copytree(here / "lib_clean", lib)
    (lib / "preferences.json").write_text(json.dumps({"appearance": "light", "english": True, "seen_version": "9.9.9"}))
    clip.write_text(json.dumps(CLIP))
    (work / "steps.txt").write_text(script(STEPS))
    out = work / "run"
    subprocess.run([sys.executable, str(here / "run.py"), str(work / "steps.txt"), str(lib), str(out)], check=True, timeout=400)
    s = states((out / "log").read_text(errors="replace"))
    bad = []

    def check(what, ok):
        print(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok: bad.append(what)

    g = lambda k, f: s.get(k, {}).get(f)
    p = lambda k, f: s.get(k + "+p45", {}).get(f)
    check("a rectangle drawn", g("made", "elements") == "1")
    d = p("dialog", "export") or ""
    check("⇧⌘E opens the dialog with a preview and a name", "preview=true" in d and "bg=true" in d and "dark=false" in d)
    check("Dark mode switches on", "dark=true" in (p("dark", "export") or ""))
    check("PNG writes a PNG", png.exists() and png.read_bytes()[:8] == b"\x89PNG\r\n\x1a\n")
    check("SVG writes an SVG without the scene", svg.exists() and svg.read_text().startswith("<svg") and "payload-type:application/vnd.excalidraw+json" not in svg.read_text())
    check("Embed scene puts the scene in the SVG", "embed=true" in (p("embed", "export") or "") and embedded.exists() and "payload-type:application/vnd.excalidraw+json" in embedded.read_text())
    check("Esc closes the dialog", p("closed", "export") == "-")
    ok = scene.exists() and json.loads(scene.read_text()).get("type") == "excalidraw" and len(json.loads(scene.read_text())["elements"]) == 1
    check("⇧⌘S writes the official .excalidraw", ok)
    check("pasted excalidraw.com JSON: the picture goes in, stored in .assets", g("pasted", "elements") == "2" and "image/png:asset" in (p("pasted", "files") or ""))
    saved = [f for f in [*out.rglob("*.excalidraw"), *lib.rglob("*.excalidraw")] if '"gridModeEnabled": true' in f.read_text(errors="replace")]
    check("the grid alone saves", p("grid", "grid") == "true" and bool(saved))
    check("Open asks first (8 elements waiting)", p("confirm", "loading") == "8")
    check("Load from file replaces the board", g("loaded", "elements") == "8" and p("loaded", "bg") == "#fff9db" and p("loaded", "locked_groups") == "1" and p("loaded", "loading") == "0")
    print(f"screenshots: {out}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
