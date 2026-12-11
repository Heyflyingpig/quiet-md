"""The board's Xiaolai font is fetched the first time a board needs it
(src/font_downloads.rs, src/board/font_hint.rs, docs/FONTS.md).

Build with --release --features devtools, then run this file. FDL_BIN selects
another build. A local HTTP server stands in for download.quiet.md
(QUIET_MD_FONT_URL, which also makes the build ignore its compiled-in copy);
the font cache is a temporary folder (QUIET_MD_FONT_DIR). Screenshots land in
the work folder printed at the end (or BOARD_FONT_OUT).

1. Online: a Chinese text on a new board first draws with the system font,
   no note at the foot of the board (#618: the download goes on unannounced;
   online-0-start, online-0b-progress; the server is deliberately slow), then
   with Xiaolai (online-1-done-*, online-1-later); the file is cached; a copy
   as SVG embeds Xiaolai.
2. Cached: a second launch uses the cache without asking the server.
2b. Prefetch: with the interface in Chinese, a new board with no text at all
   starts the download by itself, so the font is there before the first
   Chinese text (prefetch-0-board: no note).
3. Offline (no server, no cache): the board draws with the system font, the
   note says the download failed, once, with 重试 (offline-0-start; dark:
   dark-0-start), the app keeps running, and a copy as SVG goes ahead without
   Xiaolai, with a toast saying so (offline-3-copied).
"""
import http.server
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time
from hlib import scratch_dir

here = Path(__file__).resolve().parent
repo = here.parent.parent
font = repo / "assets/fonts/excalidraw/Xiaolai-Regular.ttf.zlib"
name = next(e for e in json.loads((repo / "packaging/fonts.json").read_text())["fonts"] if e["id"] == "xiaolai")["files"][0]["name"]
work = Path(os.environ.get("BOARD_FONT_OUT") or scratch_dir("quiet-board-font-"))
work.mkdir(parents=True, exist_ok=True)
serve = work / "serve"
serve.mkdir(exist_ok=True)
shutil.copy(font, serve / name)
hits = []
RATE = 2 << 20  # bytes per second: about 7 s for the font, to see the progress
FACE = "@font-face { font-family: Xiaolai;"


class Host(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=str(serve), **k)

    def do_GET(self):
        hits.append(self.path)
        path = serve / self.path.lstrip("/")
        if not path.is_file():
            return self.send_error(404)
        data = path.read_bytes()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        # Paced by the clock, not by sleeping after each chunk: a background
        # process's short sleeps can last several times longer (a 32 ms sleep
        # took over 100), which made the download outlast the script.
        start = time.monotonic()
        for i in range(0, len(data), 1 << 16):
            self.wfile.write(data[i:i + (1 << 16)])
            ahead = start + (i + (1 << 16)) / RATE - time.monotonic()
            if ahead > 0:
                time.sleep(ahead)

    def log_message(self, *a):
        pass


def script(tag):
    # the folder page's "+" › 画板, then a text (IME commit: Chinese), deselected
    return f"""move 700 700
wait 1500
row lib
wait 800
anchor create-folder
wait 300
row Board
wait 1200
key t
click 650 380
commit Hello你好，世界！白板手写
wait 200
key escape
move 1100 700
wait 500
shot {tag}-0-start
wait 3000
shot {tag}-0b-progress
wait 3200
shot {tag}-1-done-a
wait 600
shot {tag}-1-done-b
wait 600
shot {tag}-1-done-c
wait 600
shot {tag}-1-done-d
wait 2400
shot {tag}-1-later
clip clear
key cmd-a
rclick 700 390
wait 400
shot {tag}-2-menu
"""


def run(tag, url, cache, extra="", lib=here / "lib_clean"):
    out = work / tag
    out.mkdir(exist_ok=True)
    s = out / "script.txt"
    s.write_text(script(tag) + extra)
    env = {**os.environ, "QUIET_MD_FONT_URL": url, "QUIET_MD_FONT_DIR": str(cache)}
    subprocess.run([sys.executable, str(here / "run.py"), str(s), str(lib), str(out)], env=env, check=True)
    return out


def main():
    cache = work / "cache"
    shutil.rmtree(cache, ignore_errors=True)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Host)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}/"
    # the menu's "Copy to clipboard as SVG" row (see the -2-menu shot)
    copy = "row Copy to clipboard as SVG\nwait 1200\nshot {}-3-copied\nwait 1500\nclip save {}\n"

    online = run("online", url, cache, copy.format("online", work / "online" / "copy.svg"))
    assert hits == [f"/{name}"], hits
    assert (cache / name).read_bytes() == font.read_bytes(), "cached as served"
    svg = (online / "copy.svg").read_text()
    assert FACE in svg, "Xiaolai embedded"

    hits.clear()
    run("cached", url, cache)
    assert hits == [], f"the cache answers: {hits}"

    # the interface in Chinese: a board opened, nothing typed, fetches it (#618)
    zh = work / "lib-zh"
    shutil.rmtree(zh, ignore_errors=True)
    shutil.copytree(here / "lib_clean", zh)
    (zh / "preferences.json").write_text(json.dumps({"language": "zh", "english": False, "seen_version": "9.9.9"}))
    shutil.rmtree(cache)
    hits.clear()
    out = work / "prefetch"
    out.mkdir(exist_ok=True)
    (out / "script.txt").write_text("move 700 700\nwait 1500\nrow lib\nwait 800\nanchor create-folder\nwait 300\nrow 画板\nwait 2500\nshot prefetch-0-board\nwait 7000\n")
    subprocess.run([sys.executable, str(here / "run.py"), str(out / "script.txt"), str(zh), str(out)], env={**os.environ, "QUIET_MD_FONT_URL": url, "QUIET_MD_FONT_DIR": str(cache)}, check=True)
    assert hits == [f"/{name}"], f"a Chinese interface's board fetches Xiaolai unasked: {hits}"
    assert (cache / name).is_file(), "and caches it"
    server.shutdown()
    server.server_close()  # connections are refused from now on

    shutil.rmtree(cache)
    offline = run("offline", url, cache, copy.format("offline", work / "offline" / "copy.svg"))
    assert not (cache / name).exists()
    svg = (offline / "copy.svg").read_text()
    assert svg.startswith("<svg") and FACE not in svg and "@font-face { font-family: Excalifont;" in svg, "the copy goes ahead without Xiaolai"
    # the failure note in the dark theme
    dark = work / "lib-dark"
    shutil.rmtree(dark, ignore_errors=True)
    shutil.copytree(here / "lib_clean", dark)
    (dark / "preferences.json").write_text(json.dumps({"appearance": "dark", "english": True, "seen_version": "9.9.9"}))
    shutil.rmtree(cache)
    run("dark", url, cache, lib=dark)
    for tag in ("online", "cached", "prefetch", "offline", "dark"):
        assert "panicked" not in (work / tag / "log").read_text(errors="replace"), f"{tag}: panic"
    print(f"board font: ok ({work})")


if __name__ == "__main__":
    main()
