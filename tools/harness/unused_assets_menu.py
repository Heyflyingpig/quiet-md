"""设置 › 同步 › a folder's ⋯ › 检查未使用资源 no longer aborts the app (Akase, 2026-12-07).

The sweep gathered the pictures open documents use by reading every window through its handle,
this one included; from the menu's click this window is on GPUI's stack, and reading it panicked
("attempted to read a window that is already on the stack"), which aborts. Signed out (sync off)
and signed in (QUIET_CLOUD_FAKE=synced) alike: the check must list the unused picture, ↩ must move
it to .quiet/removed-assets (移出 at 777, 460), and the app must quit by itself. Build with --release --features
devtools, then run this file. FDL_BIN selects another build. Only a scratch library is used.
"""
from pathlib import Path
import os
import shutil
import subprocess
import sys
from hlib import scratch_dir

here = Path(__file__).resolve().parent
# the folder's ⋯ in 设置 › 同步 at 1440×900, by state: below the sign-in card, or the account's cards
states = {"signed-out": (1025, 570), "synced": (1025, 695)}
for state, (x, y) in states.items():
    work = scratch_dir(f"quiet-unused-{state}-")
    source = work / "source"
    shutil.copytree(here / "lib_clean", source)
    (source / "assets" / "unused.png").write_bytes(b"\x89PNG" + b"0" * 5000)
    script = work / "script.txt"
    script.write_text(f"wait 1200\nkey cmd-,\nwait 900\nclick 64 245\nwait 900\nclick {x} {y}\nwait 600\nrow Check for Unused Assets\nwait 2500\nshot confirm\nclick 777 460\nwait 1500\nquit\n")
    out = work / "run"
    env = dict(os.environ, QUIET_CLOUD_HOME=str(work / "cloud"))
    env.pop("QUIET_CLOUD_FAKE", None)
    if state != "signed-out": env["QUIET_CLOUD_FAKE"] = state
    code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)], env=env).returncode
    log = (out / "log").read_text(errors="replace")
    assert code == 0 and "PANIC" not in log, f"{state}: the app didn't get through the check; see {out / 'log'}"
    lib = out / "lib"
    assert not any((lib / d / "unused.png").exists() for d in ("assets", ".assets")), f"{state}: the unused picture is still in assets ({out}/confirm.png)"
    moved = [p.name for p in lib.rglob("unused*.png") if "removed-assets" in str(p)]
    assert moved, f"{state}: the unused picture isn't in removed-assets ({out})"
    print(f"unused assets from 设置 › 同步, {state}: checked, moved out, no crash ({out})")
