# web/build-cloud.sh's second half: the built files (wasm-bindgen's output, fonts/,
# assets-late.bin) and web/'s (cloud.html, cloud.css, boot.js, sync-worker.js, ahead.js, sw.js)
# into the site's layout, each under a name by its content.
# usage: python3 web/hash-cloud.py <built dir> <web dir> <out dir> [--fast]
import hashlib, json, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

raw, web, out = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
fast = "--fast" in sys.argv
(out / "a").mkdir(parents=True); (out / "z").mkdir()
urls = {}       # name as the sources say it → its address
compress = []   # kept only as brotli: the Worker sends it as it is

def put(name, data, packed=False):
    stem, dot, ext = Path(name).name.rpartition(".")
    # z/: kept as brotli, sent by the Worker (the edge answers for a/ itself, 404 included).
    url = f"/{'z' if packed else 'a'}/{stem}.{hashlib.sha256(data).hexdigest()[:12]}.{ext}"
    urls[name] = url
    path = out / url.lstrip("/")
    if packed: path = path.with_name(path.name + ".raw"); compress.append(path)
    path.write_bytes(data)
    return url

def text(p): return Path(p).read_text()

# The sync worker: its engine, then the script that names it.
put("quiet_sync_bg.wasm", (raw / "quiet_sync_bg.wasm").read_bytes(), packed=True)
put("quiet_sync.js", (raw / "quiet_sync.js").read_bytes())
put("ahead.js", (web / "ahead.js").read_bytes())
w = text(web / "sync-worker.js")
for n in ("quiet_sync.js", "quiet_sync_bg.wasm", "ahead.js"):
    assert f'"./{n}"' in w, n
    w = w.replace(f'"./{n}"', f'"{urls[n]}"')
put("sync-worker.js", w.encode())
# The editor, twice: with the WebGL2 fallback, and with WebGPU only (smaller); boot.js takes one.
wasm = (raw / "quiet_md_bg.wasm").read_bytes()
put("quiet_md_bg.wasm", wasm, packed=True)
put("quiet_md.js", (raw / "quiet_md.js").read_bytes())
webgpu = (raw / "quiet_md_webgpu_bg.wasm").read_bytes()
put("quiet_md_webgpu_bg.wasm", webgpu, packed=True)
put("quiet_md_webgpu.js", (raw / "quiet_md_webgpu.js").read_bytes())
# The service worker keeps the one this browser takes (sw.js?editor=…), not both.
editors = {"gl": [urls["quiet_md.js"], urls["quiet_md_bg.wasm"]], "webgpu": [urls["quiet_md_webgpu.js"], urls["quiet_md_webgpu_bg.wasm"]]}
put("assets-late.bin", (raw / "assets-late.bin").read_bytes(), packed=True)
put("guides.bin", (raw / "guides.bin").read_bytes(), packed=True)
# The parts fetched when first needed (src/web_parts.rs), not by the service worker either.
PARTS = ("katex", "mermaid")
parts = {p: {"wasm": put(f"quiet_{p}_bg.wasm", (raw / f"quiet_{p}_bg.wasm").read_bytes(), packed=True), "js": put(f"quiet_{p}.js", (raw / f"quiet_{p}.js").read_bytes())} for p in PARTS}
# The interface's other languages (src/l10n.rs): the one in use comes with the first screen, another
# when Settings switches to it; kept once fetched, like the parts.
langs = [put(f.name, f.read_bytes(), packed=True) for f in sorted(raw.glob("l10n-*.bin"))]
assert langs, "no l10n-*.bin"
# Fonts too: brotli at 11 makes them a fifth smaller than the edge's own compression.
for f in sorted((raw / "fonts").iterdir()): put(f"fonts/{f.name}", f.read_bytes(), packed=f.suffix == ".ttf")
put("cloud.css", (web / "cloud.css").read_bytes())
# The boot script, told where everything is.
manifest = {k: v for k, v in urls.items() if k in ("sync-worker.js", "quiet_md.js", "quiet_md_bg.wasm", "quiet_md_webgpu.js", "quiet_md_webgpu_bg.wasm", "assets-late.bin", "guides.bin") or k.startswith("fonts/") or k.startswith("l10n-")}
manifest["wasmSize"] = len(wasm)
manifest["webgpuSize"] = len(webgpu)
manifest["parts"] = parts
b = text(web / "boot.js")
assert "{/*ASSETS*/}" in b
put("boot.js", b.replace("{/*ASSETS*/}", json.dumps(manifest, separators=(",", ":"))).encode())

# The page: each ./name to its address.
def addr(m):
    n = m.group(1)
    assert n in urls, f"cloud.html: no {n}"
    return f'"{urls[n]}"'
(out / "index.html").write_text(re.sub(r'"\./([^"]+)"', addr, text(web / "cloud.html")))

def pack(p):
    dest = p.with_name(p.name.removesuffix(".raw") + ".br")
    subprocess.run(["brotli", "-q", "5" if fast else "11", "-w", "24", "-f", "-o", str(dest), str(p)], check=True)
    p.unlink()
with ThreadPoolExecutor() as ex: list(ex.map(pack, compress))

# The service worker: this build, and everything to keep for the next visit.
build = hashlib.sha256(json.dumps(sorted(urls.values())).encode()).hexdigest()[:12]
sw = text(web / "sw.js")
assert "__BUILD__" in sw and "__FILES__" in sw and "__EDITORS__" in sw
# A part, or a language, is kept once a page has fetched it (sw.js `file`), not downloaded beside the client;
# of the two editors, the one the page takes (EDITORS).
later = {u for p in parts.values() for u in p.values()} | set(langs) | {u for e in editors.values() for u in e}
(out / "sw.js").write_text(sw.replace("__BUILD__", build).replace("__FILES__", json.dumps(sorted(set(urls.values()) - later))).replace("__EDITORS__", json.dumps(editors)))
# Workers static assets' headers for what it serves straight (the Worker sets its own).
(out / "_headers").write_text("""/a/*
  Cache-Control: public, max-age=31536000, immutable
  X-Content-Type-Options: nosniff
/sw.js
  Cache-Control: no-cache
  X-Content-Type-Options: nosniff
""")
print(f"build {build}: {len(urls)} files")
