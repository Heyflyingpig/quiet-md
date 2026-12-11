"""Vim 编辑模式 in the window: j / k across blocks, Visual at a table's edge, an input method
while composing, and 阅读模式.

Build with --release --features devtools, then run this file (FDL_BIN selects another build;
VIM_CASES selects comma-separated cases). Libraries, scripts and logs stay in a temporary
directory; each run quits the app. Never takes focus (no `activate`).

Cases: rows (j / k into and out of a table, a code block's lines and 分栏, then back up the
same way), visual (V then j at a table's edge keeps the selection out of it; d removes the
paragraph only, the table stays whole), ime (in Insert a composition takes the keys: j is not a
Vim motion; Esc while composing drops what was not committed and is Normal;
after the Insert, one u takes all of it back), reading (in 阅读模式 Vim keys change nothing).
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

here = Path(__file__).resolve().parent
sys.path.insert(0, str(here))
from hlib import doc_file, scratch_dir  # noqa: E402

work = scratch_dir("quiet-vim-")
doc_id = "aaaaaaaa-0000-0000-0000-000000000001"
BODY = """<p>alpha one</p>
<table><tbody><tr><td><p>a1</p></td><td><p>b1</p></td></tr><tr><td><p>a2</p></td><td><p>b2</p></td></tr></tbody></table>
<p>between</p>
<pre lang="text"><code>code one
code two</code></pre>
<grid><column width-ratio="0.5"><p>left</p></column><column width-ratio="0.5"><p>right</p></column></grid>
<p>last line</p>
"""


def run(name, steps, reading=False):
    source = work / (name + "-source")
    (source / "docs").mkdir(parents=True)
    (source / "index.json").write_text(json.dumps({doc_id: {"created": 1, "modified": 1, "opened": 1, "reading": reading}}))
    (source / "preferences.json").write_text(json.dumps({
        "theme": "craft", "appearance": "light", "english": True, "seen_version": "9.9.9",
        "auto_update": False, "quick_hotkey": False, "vim": True, "vim_ime": False,
    }))
    (source / "docs" / f"{doc_id}.xml").write_text("<title>Vim</title>\n" + BODY)
    folder = work / name
    script = work / (name + ".txt")
    script.write_text("resize 1200 850\nwait 1500\nmove 1150 820\n" + steps + "\nwait 1500\nquit\n")
    subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(folder)],
                   env=dict(os.environ, FDL_NOBLINK="1"), check=True, timeout=180)
    log = (folder / "log").read_text(errors="replace")
    sels = {m[0]: (int(m[1]), int(m[2]), m[3]) for m in re.findall(r'devtools: sel (\S+) unit (-?\d+) off (\d+) .* next "(.*)"', log)}
    return sels, log, folder


def saved(folder):
    return doc_file(folder / "lib").read_text()


def keys(seq, label):
    return "".join(f"key {k}\nwait 120\n" for k in seq) + f"sel {label}\n"


def rows():
    # Units: 0 title, 1 alpha, 2 a1, 3 b1, 4 a2, 5 b2, 6 between, 7 code, 8 left, 9 right, 10 last.
    down = "".join(keys(["j"], f"d{i}") for i in range(8))
    up = "".join(keys(["k"], f"u{i}") for i in range(8))
    sels, log, folder = run("rows", "key escape\n" + keys(["g", "g"], "start") + down + up)
    seen = [sels[f"d{i}"][:2] for i in range(8)]
    back = [sels[f"u{i}"][:2] for i in range(8)]
    print("start", sels["start"], "down", seen, "up", back)
    assert sels["start"][0] == 1, sels["start"]
    units = [u for u, _ in seen]
    # Into the table's first column, out below it, through both code lines, into the columns, to the last line.
    assert units[:2] == [2, 4], units
    assert units[2] == 6, units
    assert seen[3] == (7, 0) and seen[4][0] == 7 and seen[4][1] > 0, seen
    assert units[5] in (8, 9), units
    assert 10 in units, f"j never reached the line below 分栏: {units}"
    # And back up to the start, never stuck.
    assert back[-1][0] == 1, back
    assert "panicked" not in log


def visual():
    sels, log, folder = run("visual", "key escape\n" + keys(["g", "g", "V", "j"], "vj") + keys(["d"], "after"))
    xml = saved(folder)
    print("visual", sels, xml)
    assert "alpha one" not in xml, xml
    for cell in ("a1", "b1", "a2", "b2"):
        assert f"<p>{cell}</p>" in xml, xml
    assert "panicked" not in log


def ime():
    steps = ("key escape\n" + keys(["G", "A"], "ins")
             + "mark ni\nwait 150\nkey j\nwait 150\nsel composing\ncommit 你\nwait 200\n"
             + "mark hao\nwait 150\nkey escape\nwait 200\nsel esc\n"
             + keys(["x"], "x"))
    sels, log, folder = run("ime", steps)
    xml = saved(folder)
    print("ime", sels, xml)
    assert sels["composing"][0] == 10, sels
    # `j` while composing was not Vim's (no move to another line): the script's `key` skips AppKit's
    # input method, so it reached the text as typing does; a real input method takes it itself.
    assert "<p>last linej" in xml, xml
    # Esc while composing dropped what was not committed (hao) and left Insert: the caret stepped
    # back onto 你 and `x` deleted it as a Normal command.
    assert sels["esc"][2] == "你", sels
    assert "hao" not in xml and "你" not in xml and "x" not in xml.split("last line")[-1].split("</p>")[0], xml
    assert "panicked" not in log


def ime_undo():
    steps = ("key escape\n" + keys(["G", "A"], "ins") + "type  ab\nwait 800\ntype cd\nwait 800\nkey enter\ntype ef\nkey escape\nwait 200\n"
             + keys(["u"], "undone"))
    sels, log, folder = run("undo", steps)
    xml = saved(folder)
    print("undo", sels, xml)
    # Typed slowly (pauses past the 700 ms typing merge) and over two lines: one u takes all of it.
    assert xml.rstrip().endswith("<p>last line</p>") and "last line ab" not in xml and "<p>ef" not in xml, xml


def reading():
    steps = "key escape\n" + "".join(f"key {k}\nwait 100\n" for k in ["d", "d", "x", "o", "p", "J", "~"]) + "type abc\nwait 300\nsel end\n"
    sels, log, folder = run("reading", steps, reading=True)
    xml = saved(folder)
    print("reading", sels)
    for line in BODY.strip().splitlines():
        if line.startswith("<p>"):
            assert line in xml, (line, xml)
    assert "abc" not in xml, xml
    assert "panicked" not in log


cases = {"rows": rows, "visual": visual, "ime": ime, "undo": ime_undo, "reading": reading}
for name in (os.environ.get("VIM_CASES") or ",".join(cases)).split(","):
    cases[name]()
    print("ok", name)
print("all ok; files in", work)
