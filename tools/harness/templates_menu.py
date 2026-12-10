"""新建 › 从模板新建 and 存为模板 (#603) in a scratch library, through the window.

Empty: the submenu holds 打开模板文件夹 alone with its hint (not clicked: it opens the Finder).
With templates: the keys open the submenu (↑ ↑ to 从模板新建, → into it) and ↩ copies a folder
template, its name and its page's {{date…}} filled; a click copies a document template, its
{{title}} {{weekday}} {{date}} {{time}} filled, bold kept, an unknown placeholder left; 存为模板
from a row's right-click menu adds the page to the templates. Screens in the run folders.

Needs a build with --features devtools and the `quiet` CLI beside it (FDL_BIN picks the build).
"""
import datetime, os, re, subprocess, sys, tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
binary = Path(os.environ.get("FDL_BIN") or here.parent.parent / "target" / "release" / "quiet_md")
quiet = binary.with_name("quiet")
work = Path(tempfile.mkdtemp(prefix="quiet-templates-"))
env = dict(os.environ, LANG="en_US.UTF-8", QUIET_TELEMETRY_FILE=str(work / "telemetry.json"))

def q(lib, *args):
    subprocess.run([str(quiet), *args], env=dict(env, QUIET_MD_HOME=str(lib)), check=True, capture_output=True)

def run(name, steps, lib):
    script = work / f"{name}.txt"
    script.write_text("move 900 600\nwait 2500\n" + steps + "key escape\nwait 200\nkey escape\nwait 200\nquit\n")
    out = work / f"run-{name}"
    code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(lib), str(out)], env=dict(os.environ, FDL_BIN=str(binary))).returncode
    assert code == 0, f"{name}: the run failed; see {out / 'log'}"
    return out / "lib"

open_menu = "row lib\nwait 800\nanchor create-folder\nwait 300\n"

empty = work / "empty"; empty.mkdir()
q(empty, "new", "Notes", "--md", "hello")
run("empty", open_menu + "row From Template\nwait 400\nshot empty\n", empty)

full = work / "full"; full.mkdir()
q(full, "new", "Notes", "--md", "Meeting notes body")
q(full, "mkdir", "Templates")
q(full, "new", "Weekly {{date}}", "--in", "Templates", "--md", "## {{title}} ({{weekday}})\n\n**{{date}}** at {{time}}, unknown {{nope}}\n\n- [ ] item")
q(full, "mkdir", "Kickoff {{date:YYYY-MM}}", "--in", "Templates")
q(full, "new", "Plan {{date}}", "--in", "Templates/Kickoff {{date：YYYY-MM}}", "--md", "Starts {{date:DD/MM}}")
lib = run("full", open_menu + "key up\nwait 150\nkey up\nwait 150\nkey right\nwait 300\nshot keys\nkey down\nwait 150\nkey up\nwait 150\nkey enter\nwait 1200\nshot folder\n"
          + open_menu + "row From Template\nwait 400\nrow Weekly {{date}}\nwait 1500\nshot doc\n"
          + "rrow Notes\nwait 400\nrow Save as Template\nwait 800\n" + open_menu + "row From Template\nwait 400\nshot saved\n", full)

today = datetime.date.today()
kick = lib / f"Kickoff {today:%Y-%m}"
assert (kick / f"Plan {today:%Y-%m-%d}.xml").exists(), f"folder template not filled: {sorted(p.name for p in lib.iterdir())}"
assert f"Starts {today:%d/%m}" in (kick / f"Plan {today:%Y-%m-%d}.xml").read_text()
doc = (lib / f"Weekly {today:%Y-%m-%d}.xml").read_text()
assert f"<h2>Weekly {today:%Y-%m-%d} ({today:%A})</h2>" in doc, doc
assert re.search(rf"<b>{today:%Y-%m-%d}</b> at \d\d:\d\d, unknown {{{{nope}}}}", doc), doc
assert (lib / "Templates" / "Notes.xml").exists() and (lib / "Notes.xml").exists()
assert (lib / "Templates" / "Weekly {{date}}.xml").exists(), "the template itself changed"
print(f"templates: menu, keys, placeholders, folder template and 存为模板 ok ({work})")
