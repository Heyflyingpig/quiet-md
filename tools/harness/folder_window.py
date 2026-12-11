"""在新窗口中打开 for folders, and the 导入文件夹 / 添加文件夹 wording (scratch library).

Build with --release --features devtools, then run this file. The library is a top-level folder
Notes holding a folder Project (a page Alpha inside) and a page Beta.

  window   Project's right-click menu › 在新窗口中打开: a second window, the main window's size and
           sidebar, showing Project's page; Notes' (the top-level folder's) the same, showing Notes;
           Project's page header 「…」 the same once more (four windows then)
  shots    Project's "+" menu with its 导入 submenu open (导入文件夹… with its line), Project's and Notes' 「…」 menus, in
           English and Chinese, light and dark

Pass case names to run only those. Screenshots are left in the printed folder (SHOTS_DIR: copied there too).
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
work = scratch_dir("quiet-folder-window-")


def run(name, script, lang="en", look="light"):
    """The script on a fresh library; the log."""
    out = work / name
    lib = out / "Notes"
    (lib / ".quiet").mkdir(parents=True)
    (lib / ".quiet" / "preferences.json").write_text(json.dumps({"appearance": look, "english": lang != "zh", "language": lang, "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
    (lib / "Project").mkdir()
    (lib / "Project" / "Alpha.xml").write_text("<title>Alpha</title>\n<p>Alpha text</p>\n")
    (lib / "Beta.xml").write_text("<title>Beta</title>\n<p>Beta text</p>\n")
    (out / "home").mkdir()
    (out / "s.txt").write_text("resize 1100 760\nwait 300\nmove 1050 700\nwait 1200\n" + script + "\nquit\n")
    binary = os.environ.get("FDL_BIN") or str(here.parent.parent / "target" / "release" / "quiet_md")
    env = {"HOME": str(out / "home"), "QUIET_MD_HOME": str(lib), "FDL_SCRIPT": str(out / "s.txt"), "FDL_SHOTS": str(out),
           "PATH": "/usr/bin:/bin", "FDL_NOBLINK": "1"}
    if "TMPDIR" in os.environ: env["TMPDIR"] = os.environ["TMPDIR"]
    code = subprocess.run(binary, env=env, cwd=out, stdout=open(out / "log", "w"), stderr=subprocess.STDOUT, timeout=180).returncode
    log = (out / "log").read_text(errors="replace")
    assert code == 0, f"exit {code}: {log[-1200:]}"
    return log


def case_window():
    log = run("window", """frame
rrow Project
wait 500
row Open in new window
wait 1500
windows 2
window 1
wait 500
showing Project
frame
window 0
rrow Notes
wait 500
row Open in new window
wait 1500
windows 3
window 2
wait 500
showing Notes
frame
window 0
row Project
wait 800
anchor tb-more
wait 500
row Open in new window
wait 1500
windows 4
window 3
wait 500
showing Project
frame
""")
    frames = [tuple(m.groups()) for m in re.finditer(r"devtools: frame (\d+) (\d+) sidebar (\w+) (\d+)", log)]
    assert len(frames) == 4, f"frames logged: {frames}"
    main = frames[0]
    assert main[:3] == ("1100", "760", "true"), f"main window: {main}"
    # each new window: the main window's size, its sidebar open and as wide
    assert all(f == main for f in frames[1:]), f"new windows {frames[1:]}, main window {main}"
    print(f"window ok: {frames}")


def case_shots():
    for lang in ["en", "zh"]:
        for look in ["light", "dark"]:
            run(f"shots-{lang}-{look}", f"""row Project
wait 800
anchor create-folder
wait 600
hoverrow {"Import" if lang == "en" else "导入"}
wait 600
shot plus-menu
key escape
wait 300
key escape
wait 300
rrow Project
wait 600
shot folder-menu
key escape
wait 300
anchor tb-more
wait 600
shot page-menu
key escape
wait 300
rrow Notes
wait 600
shot top-menu
key escape
wait 300
""", lang, look)
    keep = os.environ.get("SHOTS_DIR")
    if keep:
        for p in work.glob("shots-*/*.png"):
            Path(keep).mkdir(parents=True, exist_ok=True)
            shutil.copy(p, Path(keep) / f"{p.parent.name}-{p.name}")
    print(f"shots in {work}")


CASES = {"window": case_window, "shots": case_shots}
print(f"Artifacts: {work}", flush=True)
for name in sys.argv[1:] or CASES:
    CASES[name]()
