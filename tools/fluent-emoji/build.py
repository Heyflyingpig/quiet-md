"""Fluent Emoji (Microsoft, MIT) as Quiet's emoji: a shaping font and its pictures.

    python3 -m venv /tmp/fe && /tmp/fe/bin/pip install fonttools pillow
    git clone --filter=blob:none --no-checkout --depth 1 https://github.com/microsoft/fluentui-emoji <repo>
    (cd <repo> && git sparse-checkout set --no-cone '/assets/*/metadata.json' '/assets/**/3D/*' '/LICENSE' && git checkout)
    /tmp/fe/bin/python tools/fluent-emoji/build.py <repo> assets/fonts/emoji/fluent

Takes only the emoji listed in subset.txt (the most used, default skin tone). Writes
QuietFluentEmoji.ttf, a font with no outlines: one empty glyph a picture, reached from its
code point or, for a sequence (ZWJ, keycaps, FE0F), by a `ccmp` ligature, 1em wide as
Apple Color Emoji's; and fluent-3d.pack, the pictures (WebP, PX square) by glyph and the sequences the
font covers, which the app reads (src/emoji_style.rs) to route emoji to the font and draw them.
Pack, little-endian: b"QFE1", px, n images, n × (glyph, offset, length) into the data that ends the
file, n sequences, n × (glyph, count u8, count × code point), then the data.
"""
import io, json, struct, sys
from pathlib import Path
from PIL import Image
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

PX, QUALITY = 128, 82
UPEM, ASCENT, DESCENT = 800, 800, 250  # Apple Color Emoji's: lines keep their height

repo, out = Path(sys.argv[1]), Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)

def cps(s): return tuple(int(x, 16) for x in s.split())

# Only the emoji in subset.txt, in their default skin tone: the rest stay the system's (src/emoji_style.rs).
want = {tuple(ord(c) for c in e if c != "\uFE0F") for line in (Path(__file__).parent / "subset.txt").read_text().splitlines()
        if not line.startswith("#") for e in line.split()}
pictures = []  # (sequence, png path)
for meta in sorted((repo / "assets").glob("*/metadata.json")):
    d = json.loads(meta.read_text()); base = meta.parent
    seq = cps(d["unicode"])
    if tuple(c for c in seq if c != 0xFE0F) not in want: continue
    pngs = sorted((base / "3D").glob("*.png")) or sorted((base / "Default" / "3D").glob("*.png"))
    if pngs: pictures.append((seq, pngs[0]))
missing = want - {tuple(c for c in q if c != 0xFE0F) for q, _ in pictures}
if missing: sys.exit("not in Fluent Emoji: " + " ".join("".join(map(chr, m)) for m in sorted(missing)))

glyph_of = {}  # sequence -> glyph name
order = [".notdef"]
images = []    # (glyph name, png)
for seq, png in pictures:
    if seq in glyph_of: continue
    g = f"e{len(images)}"; order.append(g); images.append((g, png)); glyph_of[seq] = g

# Variants typed in the wild: without FE0F, and an emoji-presentation emoji with a redundant FE0F.
sequences = dict(glyph_of)
for seq, g in glyph_of.items():
    bare = tuple(c for c in seq if c != 0xFE0F)
    if bare != seq and len(bare) > 1: sequences.setdefault(bare, g)
    if len(seq) == 1: sequences.setdefault(seq + (0xFE0F,), g)

# Every code point in a sequence needs a glyph for the ligature: its own picture, or an empty one
# (FE0F, ZWJ, the keycap and tag marks advance nothing, the rest 1em; never drawn alone).
cmap = {seq[0]: g for seq, g in glyph_of.items() if len(seq) == 1}
# An emoji whose picture is reached with FE0F (❤️): its code point alone maps to the picture too, so
# it draws where the shaper leaves the variation selector out of the ligature (DirectWrite does);
# the app sends that code point here only with its FE0F.
for seq, g in glyph_of.items():
    if len(seq) == 2 and seq[1] == 0xFE0F: cmap.setdefault(seq[0], g)
zero = {0xFE0F, 0x200D, 0x20E3} | set(range(0xE0020, 0xE0080)) | set(range(0x1F3FB, 0x1F400))
advance = {g: UPEM for g in order}
for seq in sequences:
    for c in seq:
        if c not in cmap:
            g = f"u{c:04X}"; cmap[c] = g; order.append(g); advance[g] = 0 if c in zero else UPEM

# GPUI's macOS text system drops a font without an "m" (gpui_apple `load_family`): an empty one, never reached.
if 0x6D not in cmap: cmap[0x6D] = "m"; order.append("m"); advance["m"] = UPEM

fea = ["languagesystem DFLT dflt;", "languagesystem latn dflt;", "feature ccmp {"]
for seq, g in sorted(sequences.items(), key=lambda kv: -len(kv[0])):
    if len(seq) > 1: fea.append(f"  sub {' '.join(cmap[c] for c in seq)} by {g};")
fea.append("} ccmp;")

fb = FontBuilder(UPEM, isTTF=True)
fb.setupGlyphOrder(order)
fb.setupCharacterMap(cmap)
empty = TTGlyphPen(None).glyph()
fb.setupGlyf({g: empty for g in order})
fb.setupHorizontalMetrics({g: (advance[g], 0) for g in order})
fb.setupHorizontalHeader(ascent=ASCENT, descent=-DESCENT)
name = "Quiet Fluent Emoji"
fb.setupNameTable({"familyName": name, "styleName": "Regular", "uniqueFontIdentifier": "QuietFluentEmoji-Regular", "fullName": name, "psName": "QuietFluentEmoji-Regular",
                   "version": "Version 1.0", "copyright": "Fluent Emoji (c) Microsoft Corporation, MIT License"})
fb.setupOS2(sTypoAscender=ASCENT, sTypoDescender=-DESCENT, usWinAscent=ASCENT, usWinDescent=DESCENT)
fb.setupPost()
addOpenTypeFeaturesFromString(fb.font, "\n".join(fea))
# The box the pictures are drawn in (src: gpui `bitmap_emoji_bounds`, up to 1.3em wide and tall),
# not the empty outlines': GPUI skips glyphs whose font box misses the clip (a sidebar row's).
head = fb.font["head"]
head.xMin, head.yMin, head.xMax, head.yMax = 0, -int(0.35 * UPEM), int(1.35 * UPEM), int(1.3 * UPEM)
fb.font.recalcBBoxes = False
fb.save(out / "QuietFluentEmoji.ttf")

gid = {g: i for i, g in enumerate(order)}
blobs = []
for g, png in images:
    im = Image.open(png).convert("RGBA").resize((PX, PX), Image.LANCZOS)
    b = io.BytesIO(); im.save(b, "WEBP", quality=QUALITY, method=6); blobs.append((gid[g], b.getvalue()))
head = bytearray(b"QFE1") + struct.pack("<II", PX, len(blobs))
off = 0
for i, b in blobs: head += struct.pack("<III", i, off, len(b)); off += len(b)
head += struct.pack("<I", len(sequences))
for seq, g in sorted(sequences.items()): head += struct.pack("<IB", gid[g], len(seq)) + b"".join(struct.pack("<I", c) for c in seq)
(out / "fluent-3d.pack").write_bytes(bytes(head) + b"".join(b for _, b in blobs))
(out / "LICENSE").write_text((repo / "LICENSE").read_text())
print(f"{len(images)} pictures, {len(sequences)} sequences, {len(order)} glyphs; pack {(out / 'fluent-3d.pack').stat().st_size / 1e6:.1f} MB")
