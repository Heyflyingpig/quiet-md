"""文件夹级排序: a folder's own sort, under the global one.

Build with --release --features devtools, then run this file. One temporary library
(lib: folder Alpha with folder Sub inside and pages Apple/Banana/Cherry and
Kiwi/Lemon, folder Beta with Mango/Avocado, pages Delta/Echo at the top) gets the
global Title·descending; Alpha then gets Title·ascending for itself from its row's
right-click menu (排序 › Title), and follows the global again from its page's 显示 menu
(仅此文件夹 › Follow global) and from the row's menu. The sidebar's rows are read back from
the `row` step's list (the last step asks for a row that is not there, so the run
ends with exit code 3), and the library's settings.json is read on disk:

  set        Alpha's row menu: Sort › Title — Alpha and Sub ascending, everything
             else descending; folder_sorts keeps {alpha: title/asc} beside the global
  restart    a second run on the same library: the same rows, from the settings alone
  follow     显示 › This folder only › Follow global removes the entry: every folder
             descending again
  menu-set   Sort › Title again: the setting is saved
  menu-clear Sort › Follow global: the entry is gone
  shots      (SHOTS_DIR set) both menus with the submenu open, light and dark

Every scenario opens Beta, Alpha and Sub first, so which folders a run restores
expanded cannot change the rows. Screenshots are left in the printed folder. On
Windows the scripted pointer steps need a devtools build with mouse events (this
feature's verification used a temporary local driver patch, not committed); macOS
builds synthesize them natively.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from hlib import scratch_dir

here = Path(__file__).resolve().parent
repo = here.parent.parent
work = scratch_dir("quiet-folder-sort-")
PREFS = lambda look="light": json.dumps({"appearance": look, "english": True, "language": "en", "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False})
PROBE = "row __rows__\n"
# Beta, Alpha and Sub opened: all three expanded, whatever the last run left open.
OPEN_ALL = "row Beta\nwait 600\nrow Alpha\nwait 700\nrow Sub\nwait 700\n"


def make_lib():
    """A legacy-layout library whose hand order (newest first) is the reverse of the title order."""
    lib = work / "lib"
    (lib / ".quiet").mkdir(parents=True)
    (lib / ".quiet" / "preferences.json").write_text(PREFS())
    for folder in ["Alpha/Sub", "Beta"]:
        (lib / folder).mkdir(parents=True)
    pages = {"Alpha/Apple": "Apple", "Alpha/Banana": "Banana", "Alpha/Cherry": "Cherry",
             "Alpha/Sub/Kiwi": "Kiwi", "Alpha/Sub/Lemon": "Lemon",
             "Beta/Mango": "Mango", "Beta/Avocado": "Avocado", "Delta": "Delta", "Echo": "Echo"}
    for rel, title in pages.items():
        (lib / f"{rel}.xml").write_text(f"<title>{title}</title>\n<p>{title} body</p>\n")
    newest_first = ["Echo", "Delta", "Beta/Avocado", "Beta/Mango", "Alpha/Cherry",
                    "Alpha/Banana", "Alpha/Apple", "Alpha/Sub/Lemon", "Alpha/Sub/Kiwi"]
    for i, rel in enumerate(newest_first):
        stamp = time.mktime((2026, 1, 1, 0, i, 0, 0, 0, -1))
        os.utime(lib / f"{rel}.xml", (stamp, stamp))
    return lib


def run(name, script):
    """The script on the library; its exit code, log, sidebar rows (probe) and settings."""
    out = work / name
    out.mkdir()
    (work / "home").mkdir(exist_ok=True)
    s = work / f"{name}.txt"
    s.write_text("resize 1300 850\nwait 400\nmove 700 500\nwait 1500\n" + script + PROBE, encoding="utf-8")
    exe = os.environ.get("FDL_BIN") or str(repo / "target" / "release" / ("quiet_md.exe" if os.name == "nt" else "quiet_md"))
    env = dict(os.environ, HOME=str(work / "home"), QUIET_MD_HOME=str(work / "lib"), FDL_SCRIPT=str(s),
               FDL_SHOTS=str(out), FDL_NOBLINK="1", FDL_ANIMATE="1")
    code = subprocess.run([exe], env=env, cwd=out, stdout=open(out / "log", "w"), stderr=subprocess.STDOUT, timeout=300).returncode
    log = (out / "log").read_text(errors="replace")
    seen = re.search(r'titled "__rows__"; shown: (\[.*\])', log)
    assert code == 3 and seen, f"exit {code}: {log[-800:]}"
    return [r for r in json.loads(seen.group(1)) if r != "Settings"], out


def settings():
    path = work / "lib" / ".quiet" / "settings.json"
    return json.loads(path.read_text()) if path.is_file() else {}


def expected(ascending_in_alpha):
    if ascending_in_alpha:
        return ["lib", "Echo", "Delta", "Beta", "Mango", "Avocado", "Alpha", "Apple", "Banana", "Cherry", "Sub", "Kiwi", "Lemon"]
    return ["lib", "Echo", "Delta", "Beta", "Mango", "Avocado", "Alpha", "Sub", "Lemon", "Kiwi", "Cherry", "Banana", "Apple"]


def case_set():
    script = ("row Alpha\nwait 900\n"
              # global: Title picked twice (the second pick flips 降序)
              "anchor page-view\nwait 400\nrow Title\nwait 500\n"
              "anchor page-view\nwait 400\nrow Title\nwait 500\n"
              # Alpha alone: Sort › Title (first pick: 升序)
              "rrow Alpha\nwait 600\nhoverrow Sort\nwait 500\nrow Title\nwait 600\n"
              "shot 01-alpha-page\nrow Sub\nwait 800\nshot 02-sub-page\nrow Beta\nwait 800\nshot 03-beta-page\n")
    rows, _ = run("set", script)
    assert rows == expected(True), rows
    s = settings()
    assert (s.get("home_sort"), s.get("home_sort_dir")) == ("title", "desc"), s
    sorts = s.get("folder_sorts", {})
    assert len(sorts) == 1 and list(sorts.values())[0] == {"sort": "title", "dir": "asc"}, s
    return next(iter(sorts))


def case_restart(alpha):
    script = "row Alpha\nwait 900\nshot 10-alpha-restart\nrow Sub\nwait 800\nshot 11-sub-restart\n" + OPEN_ALL
    rows, _ = run("restart", script)
    assert rows == expected(True), rows
    assert list(settings().get("folder_sorts", {})) == [alpha], f"the folder id stays {alpha}: {settings()}"


def case_follow():
    script = ("row Alpha\nwait 900\nanchor page-view\nwait 400\nhoverrow This folder only\nwait 500\nrow Follow global\nwait 600\n"
              "shot 20-alpha-follow\nrow Sub\nwait 800\nshot 21-sub-follow\n" + OPEN_ALL)
    rows, _ = run("follow", script)
    assert rows == expected(False), rows
    assert "folder_sorts" not in settings(), settings()


def case_menu_set(alpha):
    script = "rrow Alpha\nwait 600\nhoverrow Sort\nwait 500\nshot 30-alpha-menu\nrow Title\nwait 700\n" + OPEN_ALL
    rows, _ = run("menu-set", script)
    assert rows == expected(True), rows
    assert settings().get("folder_sorts") == {alpha: {"sort": "title", "dir": "asc"}}, settings()


def case_menu_clear():
    script = "rrow Alpha\nwait 600\nhoverrow Sort\nwait 500\nshot 40-alpha-menu-again\nrow Follow global\nwait 700\nrow Alpha\nwait 800\n" + OPEN_ALL
    rows, _ = run("menu-clear", script)
    assert rows == expected(False), rows
    assert "folder_sorts" not in settings(), settings()


def case_shots(dest):
    """Alpha set on its own; its row's menu and its page's 显示 menu with the submenu open, both looks."""
    import shutil
    for look in ["light", "dark"]:
        (work / "lib" / ".quiet" / "preferences.json").write_text(PREFS(look))
        # set once: picking Title again would flip it
        first = "rrow Alpha\nwait 600\nhoverrow Sort\nwait 500\nrow Title\nwait 600\n" if look == "light" else ""
        script = (first + OPEN_ALL +
                  "rrow Alpha\nwait 600\nhoverrow Sort\nwait 600\nshot row-menu\nkey escape\nwait 300\nkey escape\nwait 300\n"
                  "row Alpha\nwait 900\nanchor page-view\nwait 400\nhoverrow This folder only\nwait 600\nshot view-menu\nkey escape\nwait 300\nkey escape\nwait 300\n"
                  "row Sub\nwait 900\nshot sub-inherits\n")
        rows, out = run(f"shots-{look}", script)
        assert rows == expected(True), rows
        for png in out.glob("*.png"):
            shutil.copy(png, Path(dest) / f"{look}-{png.name}")
    (work / "lib" / ".quiet" / "preferences.json").write_text(PREFS())


make_lib()
alpha = case_set()
case_restart(alpha)
case_follow()
case_menu_set(alpha)
case_menu_clear()
if os.environ.get("SHOTS_DIR"):
    case_shots(os.environ["SHOTS_DIR"])
print("ok folder-sort")
print(work)
