"""设置 › 通用 › 你的资料 (0.2.7): a name and a picture with no cloud account. The old 评论署名 comes over as the
name (preferences.json's `comment_author` read as `profile_name`); 选择图片… (a scripted `pick`) opens the
dialog that cuts it round, a drag moves it, 保存 keeps a square PNG in the settings folder, not among the
library's pages; a comment written under that name then shows the picture. 移除 takes it away again. Build with
--release --features devtools, then run this file. FDL_BIN selects another build. Needs Pillow. Only a
scratch library is used; SHOTS_DIR keeps the screenshots, APPEARANCE=dark takes them dark.
"""
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile
from PIL import Image, ImageDraw

here = Path(__file__).resolve().parent
work = Path(tempfile.mkdtemp(prefix="quiet-profile-"))
source = work / "source"
(source / ".quiet").mkdir(parents=True)
(source / ".quiet" / "preferences.json").write_text(json.dumps({"comment_author": "韩梅梅", "language": "zh", "appearance": os.environ.get("APPEARANCE", "")}))
(source / "计划.xml").write_text("""<title>计划</title>
<p>进度落后两周，需要<span comment-ids="cprofile0001">协调法务</span>尽快回复。</p>
<comments>
  <comment id="cprofile0001" quote="协调法务">
    <reply id="rprofile0001" author="韩梅梅" at="2026-12-05T19:14:45.760Z">法务那边我来跟进</reply>
    <reply id="rprofile0002" author="李雷" at="2026-12-05T19:20:45.760Z">好的</reply>
  </comment>
</comments>
""")
# a landscape picture: an orange disc left of centre on blue
pic = work / "me.jpg"
im = Image.new("RGB", (900, 600), (40, 90, 200))
ImageDraw.Draw(im).ellipse((180, 150, 480, 450), fill=(240, 140, 40))
im.save(pic, quality=92)
out = work / "run"
script = work / "script.txt"
script.write_text("\n".join([
    "resize 1440 900", "wait 1500", "row 设置", "wait 800", "shot settings",
    f"pick {pic}", "clickat profile-avatar", "wait 600", "shot crop",
    "downat avatar-stage", "dragat avatar-stage 0.6 0.5", "dragat avatar-stage 0.7 0.5", "upat avatar-stage 0.7 0.5", "wait 200", "shot moved",
    "clickat avatar-save", "wait 600", "shot saved",
    "key escape", "wait 500", "row 计划", "wait 900", "move 700 850", "wait 300", "shot comment",
    "quit", ""]))
code = subprocess.run([sys.executable, str(here / "run.py"), str(script), str(source), str(out)]).returncode
log = (out / "log").read_text(errors="replace")
assert code == 0 and "PANIC" not in log, f"the run failed; see {out / 'log'}"
lib = out / "lib"
prefs = json.loads(next(lib.rglob("preferences.json")).read_text())
assert prefs.get("profile_name") == "韩梅梅" and "comment_author" not in prefs, f"评论署名 didn't become the name: {prefs}"
avatars = [p for p in lib.rglob("avatar-*.png")]
assert len(avatars) == 1 and prefs.get("profile_avatar") == avatars[0].name, f"the picture wasn't kept: {avatars} {prefs}"
assert avatars[0].parent.name == ".quiet", f"the picture went among the pages: {avatars[0]}"
a = Image.open(avatars[0])
assert a.size[0] == a.size[1] >= 64, a.size
# dragged right, the circle moved left onto the orange disc: its middle is orange
r, g, b = a.convert("RGB").getpixel((a.size[0] // 2, a.size[1] // 2))[:3]
assert r > 180 and b < 120, f"the drag didn't move what is kept: middle {r, g, b}"
# 移除: the initial again, the file gone (a second run on the library as the first left it)
again = work / "again.txt"
again.write_text("\n".join(["resize 1440 900", "wait 1500", "row 设置", "wait 800", "clickat profile-remove", "wait 400", "shot removed",
    "key escape", "wait 500", "row 计划", "wait 900", "move 700 850", "wait 300", "shot comment-removed", "quit", ""]))
out2 = work / "run2"
code = subprocess.run([sys.executable, str(here / "run.py"), str(again), str(lib), str(out2)]).returncode
assert code == 0, f"the second run failed; see {out2 / 'log'}"
prefs = json.loads(next((out2 / "lib").rglob("preferences.json")).read_text())
assert prefs.get("profile_name") == "韩梅梅" and not prefs.get("profile_avatar") and not list((out2 / "lib").rglob("avatar-*.png")), f"移除 left the picture: {prefs}"
if os.environ.get("SHOTS_DIR"):
    d = Path(os.environ["SHOTS_DIR"]); d.mkdir(parents=True, exist_ok=True)
    for f in [*out.glob("*.png"), *out2.glob("*.png")]: shutil.copy(f, d / f.name)
print(f"profile: 评论署名 carried over, the picture cut ({a.size[0]}px) and kept in the settings folder, 移除 took it away ({out})")
