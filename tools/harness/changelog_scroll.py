"""设置 › 更新日志 scrolls without laying out every version's notes (2026-12-11).

The page redraws every frame it scrolls, and it built and laid out the notes of every open version
each time: with ten versions open a frame took 4.9 ms on an M5 Pro, the whole of a slower Mac's or
Low Power Mode's budget. Now only the versions in and near the view are built, the rest standing at
their measured height (releases.rs), so a frame costs about the same however many are open.

Opens the page at 1280×800 in English and Chinese, scrolls it with the newest version open, then
with ten open, and fails when the second costs more than 2.5 times the first (before the change it
was over 4 times). Build with --release --features devtools, then run this file. FDL_BIN selects
another build. Only a scratch library is used.
"""
from pathlib import Path
import json
import re
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
# the folded versions' headers in the page's view (top, 1280×800), newest first: 0.2.10 is at 357,
# the next nine 46 points apart below it; folding 0.2.10 first, then opening from the lowest up
# keeps each click where it was aimed
heads = [357 + 46 * i for i in range(1, 10)]
clicks = "".join(f"click 480 {y}\nwait 300\n" for y in [357] + heads[::-1] + [357])
p50 = re.compile(r'bench "wheel 800 500 (-?\d+)" x(\d+):.*?frame \[p50 ([\d.]+) p95 ([\d.]+)')
for lang, (settings, page) in {"en": ("Settings", "Changelog"), "zh": ("设置", "更新日志")}.items():
    work = Path(tempfile.mkdtemp(prefix=f"quiet-changelog-{lang}-"))
    source = work / "source"
    (source / ".quiet").mkdir(parents=True)
    prefs = {"language": lang, "english": lang == "en"}
    (source / ".quiet" / "preferences.json").write_text(json.dumps(prefs))
    script = work / "script.txt"
    script.write_text(f"resize 1280 800\nwait 1500\nrow {settings}\nwait 900\nrow {page}\nwait 1200\n"
        "bench 60 wheel 800 500 40\nbench 60 wheel 800 500 -40\n"
        f"{clicks}wait 500\nshot open\nbench 300 wheel 800 500 40\nbench 300 wheel 800 500 -40\nquit\n")
    out = work / "run"
    code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode
    log = (out / "log").read_text(errors="replace")
    runs = [(int(n), float(a), float(b)) for _, n, a, b in p50.findall(log)]
    assert code == 0 and len(runs) == 4, f"{lang}: the page didn't scroll through; see {out / 'log'}"
    one = sum(a for n, a, _ in runs[:2]) / 2
    ten = sum(a for n, a, _ in runs[2:]) / 2
    print(f"更新日志 {lang}: frame p50 {one:.2f} ms with the newest open, {ten:.2f} ms with ten open ({out})")
    assert ten <= one * 2.5, f"{lang}: a frame costs {ten / one:.1f}× as much with ten versions open: the page lays out what is out of view ({out}/open.png)"
