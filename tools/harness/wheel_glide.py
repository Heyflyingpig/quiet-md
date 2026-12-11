"""A mouse wheel's notch glides in instead of jumping (vendor patch 0123, 2026-12-11).

A wheel without precise deltas sends lines a notch at a time, and GPUI scrolled them at once: a
user found scrolling with a mouse jerky. Now each notch eases out over 140 ms, as Safari and Chrome
scroll one, and notches turned during a glide add to where it is heading.

On a document (lib_clean's) and on 设置 › 更新日志 at 1280×800, `trace` sends notches of 3 lines and
logs the scroll after every 8 ms frame, first with the glide off (`wheelglide off`, GPUI's old
behaviour), then on. Off, a notch's whole distance is there at the first frame; on, the first frame
has less than half of it, the scroll never moves back, and it comes to the same place within 250 ms;
three notches 60 ms apart end exactly as far as with the glide off. Build with --release --features
devtools, then run this file. FDL_BIN selects another build. Only scratch libraries are used.
"""
from pathlib import Path
import collections
import subprocess
import sys
import tempfile

here = Path(__file__).resolve().parent
traces = "wheelglide off\ntrace 250 off1 3 1\ntrace 350 off3 3 3 60\nwheelglide on\ntrace 250 on1 3 1\ntrace 350 on3 3 3 60\n"
pages = {
    # the folder page's one document, opened by its card
    "document": "click 417 201\nwait 1500\n",
    "changelog": "row Settings\nwait 900\nrow Changelog\nwait 1200\n",
}
for page, open_it in pages.items():
    work = Path(tempfile.mkdtemp(prefix=f"quiet-wheel-{page}-"))
    script = work / "script.txt"
    script.write_text("resize 1280 800\nwait 2500\n" + open_it + traces + "quit\n")
    out = work / "run"
    code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(here / "lib_clean"), str(out)]).returncode
    log = (out / "log").read_text(errors="replace")
    runs = collections.defaultdict(list)
    for line in log.splitlines():
        p = line.split()
        if line.startswith("devtools: trace ") and len(p) == 5 and p[4] != "none": runs[p[2]].append((float(p[3]), float(p[4])))
    assert code == 0 and all(runs[k] for k in ("off1", "off3", "on1", "on3")), f"{page}: no scroll was traced; see {out / 'log'}"
    # each run starts where the last ended: the run before it's last place
    order = ["off1", "off3", "on1", "on3"]
    start = {k: (runs[order[i - 1]][-1][1] if i else None) for i, k in enumerate(order)}
    notch = runs["off3"][-1][1] - runs["off1"][-1][1]  # three notches with the glide off
    step = notch / 3
    assert step > 10, f"{page}: three notches scrolled {notch:.0f}pt; see {out / 'log'}"
    first_on = runs["on1"][0][1] - start["on1"]
    assert runs["off3"][0][1] - start["off3"] >= step - 0.5, f"{page}: with the glide off a notch didn't jump at once ({out / 'log'})"
    assert first_on < step / 2, f"{page}: the first frame of a glide scrolled {first_on:.1f} of {step:.1f}pt: it jumped ({out / 'log'})"
    for k in ("on1", "on3"):
        ys = [start[k]] + [y for _, y in runs[k]]
        assert all(b >= a - 0.01 for a, b in zip(ys, ys[1:])), f"{page}: {k} moved back: {ys}"
    settled = next((t for t, y in runs["on1"] if abs(y - (start["on1"] + step)) < 0.5), None)
    assert settled is not None and settled <= 250, f"{page}: a gliding notch hadn't arrived by 250 ms ({runs['on1'][-1]})"
    glided = runs["on3"][-1][1] - start["on3"]
    assert abs(glided - notch) < 0.5, f"{page}: three gliding notches went {glided:.1f}pt, not {notch:.1f}"
    print(f"wheel glide, {page}: a notch {step:.0f}pt, first frame {first_on:.1f}pt, there at {settled:.0f} ms; three notches {glided:.0f}pt as without ({out})")
