// Starts the web client (cloud.html). web/build-cloud.sh fills in where each file is (their
// names change with their content: they are kept a year, and only the page is asked for
// again), and the wasm's size, for the bar.
window.QUIET_ASSETS = {/*ASSETS*/};
// Says to src/web.rs that this page is the cloud client, not the site's demo, and keeps
// this load's errors for debugging.
window.QUIET_CLOUD = true;
window.quietErrors = [];
const err = console.error.bind(console);
console.error = (...a) => { window.quietErrors.push(a.map(String).join(" ").slice(0, 600)); err(...a); };

const A = window.QUIET_ASSETS;
// The parts fetched when first needed (src/web_parts.rs): KaTeX, Mermaid.
window.quietPart = (name) => import(A.parts[name].js).then(async (m) => { await m.default({ module_or_path: A.parts[name].wasm }); return m; });
const status = (t) => { document.getElementById("status").textContent = t; };
// WebAssembly SIMD (.cargo/config.toml): a function returning a v128, as wasm-feature-detect checks it.
const simd = () => { try { return WebAssembly.validate(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11])); } catch { return false; } };
if (!("Worker" in window) || !navigator.storage?.getDirectory || !simd()) status("This browser can't run Quiet. Please use a recent Chrome, Edge, Firefox or Safari.");
else start();

// The editor's two builds (web/build-cloud.sh): WebGPU only, 0.45 MB smaller, where the browser gives an
// adapter (as gpui's own probe asks), else the one that can draw with WebGL2. A browser whose WebGPU
// then won't start (gpui_web calls quietWebGpuFailed) takes the WebGL2 one from then on, loading again.
function editor() {
  // Here, not at the top level: start() runs above, before a top-level const is set.
  const GL = "quiet-webgl";
  const gl = { js: A["quiet_md.js"], wasm: A["quiet_md_bg.wasm"], size: A.wasmSize, name: "gl" };
  const webgpu = { js: A["quiet_md_webgpu.js"], wasm: A["quiet_md_webgpu_bg.wasm"], size: A.webgpuSize, name: "webgpu" };
  let failed = false;
  try { failed = !!localStorage.getItem(GL); } catch { /* storage refused: WebGPU's failure loads again each time */ }
  // Once: a second reload would cancel the first.
  let reloading = false;
  window.quietWebGpuFailed = () => {
    if (reloading) return;
    reloading = true;
    try { localStorage.setItem(GL, "1"); location.reload(); } catch { /* left as it is */ }
  };
  if (failed || !navigator.gpu) return Promise.resolve(gl);
  return navigator.gpu.requestAdapter().then((a) => (a ? webgpu : gl), () => gl);
}

function start() {
  // The editor downloads; meanwhile the sync worker reads this browser's copies and asks who is
  // signed in. src/cloud/web.rs takes the worker over and hears what it said in the meantime.
  const worker = new Worker(A["sync-worker.js"], { type: "module" });
  const early = [];
  worker.onmessage = (e) => early.push(e.data);
  worker.postMessage({ t: "hello", library: new URLSearchParams(location.search).get("library") });
  window.quietSync = { worker, early };
  keepPictures();
  const bar = skeleton();
  const words = loading();
  const which = editor();
  const wasm = which.then((e) => download(bar, words, e));
  which.then((e) => import(e.js))
    .then(({ default: init }) => init({ module_or_path: wasm }))
    .then(() => which)
    .then((e) => navigator.serviceWorker?.register(`/sw.js?editor=${e.name}`).catch((err) => console.warn("service worker", err)))
    .catch((e) => { document.getElementById("skeleton")?.remove(); status(`This browser could not start Quiet (${e}).`); console.error(e); });
}

/** Words under the skeleton once loading takes a while (on a phone, many seconds): how much of the
 * editor has come, then that it starts; gone once the editor has drawn. */
function loading() {
  const zh = /^zh/i.test(navigator.language || "");
  const note = document.createElement("div"); note.id = "loading";
  let pct = 0, started = false;
  const show = () => { note.textContent = started ? (zh ? "正在启动…" : "Starting…") : `${zh ? "正在加载 Quiet" : "Loading Quiet"} · ${pct}%`; };
  const shown = setTimeout(() => { if (window.quietDrawn) { show(); document.body.append(note); } }, 1500);
  const drawn = window.quietDrawn;
  window.quietDrawn = () => { clearTimeout(shown); note.remove(); drawn?.(); };
  return { at(p) { pct = p; show(); }, starting() { started = true; show(); } };
}

/** The wasm, compiled as it comes (application/wasm), with how much has come on the bar and in words. */
async function download(bar, words, editor) {
  const r = await fetch(editor.wasm, { priority: "high" });
  if (!r.ok || !r.body) throw new Error(`the editor didn't download (HTTP ${r.status})`);
  let got = 0;
  const counted = r.body.pipeThrough(new TransformStream({
    transform(chunk, c) { got += chunk.byteLength; const f = Math.min(1, got / editor.size); bar.style.transform = `scaleX(${f})`; words.at(Math.floor(f * 100)); c.enqueue(chunk); },
    // Downloaded: the bar turns to a light running along it while the editor compiles and starts.
    flush() { bar.parentElement.classList.add("starting"); words.starting(); performance.mark("quiet-wasm"); },
  }));
  return new Response(counted, { headers: { "Content-Type": "application/wasm" } });
}

/** Pictures for the next visit's skeleton, when src/web.rs `snap_tick` asks: read off the canvas inside
 * the task that drew the frame, the only time a GPU canvas still holds it. The sidebar's (`quiet.snap`),
 * and the whole window's (`quiet.full`): with the window at the same size, the next visit shows that at
 * once, before the editor has even downloaded, and the editor's first frame takes its place. */
function keepPictures() {
  const raf = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (cb) => raf((t) => { cb(t); if (window.quietSnapWanted) picture(); });
}
function picture() {
  const want = window.quietSnapWanted, c = document.querySelector("canvas");
  if (window.quietNoPictures) { window.quietSnapWanted = null; return; }
  if (!c?.clientWidth) return;
  window.quietSnapWanted = null;
  const k = c.width / c.clientWidth, w = Math.round(want.side * k), h = c.height;
  const snap = { v: 1, side: want.side, foot: want.foot, dark: want.dark, dpr: k, vh: c.clientHeight };
  try {
    // A frame the editor didn't draw reads empty: wait for one it does.
    const probe = document.createElement("canvas"); probe.width = 48; probe.height = 30;
    const pg = probe.getContext("2d", { willReadFrequently: true });
    pg.drawImage(c, 0, 0, 48, 30);
    const thumb = pg.getImageData(0, 0, 48, 30).data;
    let ink = false; for (let i = 3; i < thumb.length; i += 4) if (thumb[i]) { ink = true; break; }
    if (!ink) { window.quietSnapWanted = want; return; }
    if (want.full) fullPicture(c, k, want.dark, thumb);
    if (!want.side_too) return;
    if (w) {
      const o = document.createElement("canvas"); o.width = w; o.height = h;
      o.getContext("2d").drawImage(c, 0, 0, w, h, 0, 0, w, h);
      snap.url = o.toDataURL("image/webp", 0.92);
    }
    if (!window.quietNoPictures) localStorage.setItem("quiet.snap", JSON.stringify(snap));
  } catch (e) { console.warn("sidebar picture", e); }
}
/** The whole window, copied now (still in the frame's task) and encoded off the main thread; skipped when
 * it looks as it did at the last one (`thumb`, a 48×30 reading of it). */
let lastThumb = null, encoding = false;
function fullPicture(c, k, dark, thumb) {
  if (encoding || typeof OffscreenCanvas === "undefined") return;
  if (lastThumb && lastThumb.length === thumb.length) { let d = 0; for (let i = 0; i < thumb.length; i++) d += Math.abs(thumb[i] - lastThumb[i]); if (d < 600) return; }
  lastThumb = thumb;
  const o = new OffscreenCanvas(c.width, c.height);
  o.getContext("2d").drawImage(c, 0, 0);
  const meta = { v: 1, w: c.clientWidth, h: c.clientHeight, dpr: k, dark };
  encoding = true;
  // Half resolution on a sharp screen: a few hundred KB, enough for the moment it shows.
  const s = k > 1.5 ? 0.6 : 1, small = new OffscreenCanvas(Math.round(c.width * s), Math.round(c.height * s));
  const g = small.getContext("2d"); g.imageSmoothingQuality = "high"; g.drawImage(o, 0, 0, small.width, small.height);
  small.convertToBlob({ type: "image/webp", quality: 0.82 })
    .then((b) => new Promise((ok, no) => { const r = new FileReader(); r.onload = () => ok(r.result); r.onerror = no; r.readAsDataURL(b); }))
    .then((url) => { if (!window.quietNoPictures && String(url).startsWith("data:image/webp")) try { localStorage.setItem("quiet.full", JSON.stringify({ ...meta, url })); } catch { localStorage.removeItem("quiet.full"); } })
    .catch((e) => console.warn("window picture", e))
    .finally(() => { encoding = false; });
}

/** The window as the editor will draw it, until it does (src/web.rs calls `quietDrawn`): the sidebar as
 * it was last time (its picture, `picture`) when the window is as it was, else drawn like src/sidebar.rs
 * lays it out with the folders and the account of the last visit (grey rows on a first); the note's
 * lines in grey under a drifting light, and the download's bar. */
function skeleton() {
  let shell = {}, snap = null;
  try { shell = JSON.parse(localStorage.getItem("quiet.shell") || "{}"); snap = JSON.parse(localStorage.getItem("quiet.snap") || "null"); } catch {}
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };
  // Inter as the editor draws in it (src/web.rs FONTS); CJK falls back to the browser's, as the editor's does.
  // Read with fetch, as the page preloads them and the editor reads them: a FontFace given the url
  // asks again (a font request doesn't take a fetch preload), and on a phone each is another 160 KB.
  for (const [f, wt] of [["Regular", 400], ["Medium", 500], ["SemiBold", 600]]) if (A[`fonts/Inter-${f}.ttf`]) {
    fetch(A[`fonts/Inter-${f}.ttf`]).then((r) => r.arrayBuffer()).then((b) => { const face = new FontFace("QuietInter", b, { weight: String(wt) }); document.fonts.add(face); return face.load(); }).catch(() => {});
  }
  const root = el("div", "sk"); root.id = "skeleton";
  const dark0 = matchMedia("(prefers-color-scheme: dark)").matches;
  // The whole window as it was at the end of the last visit, when it is the same size now: shown at
  // once, and the editor's first frame (the same picture, live) takes its place without a fade.
  let full = null;
  try { full = JSON.parse(localStorage.getItem("quiet.full") || "null"); } catch {}
  if (full?.v === 1 && full.w === innerWidth && full.h === innerHeight && Math.abs(full.dpr - devicePixelRatio) < 0.01 && full.dark === dark0 && String(full.url).startsWith("data:image/webp")) {
    root.classList.add("full");
    const img = el("img"); img.alt = ""; img.setAttribute("elementtiming", "quiet-picture"); img.src = full.url; img.decoding = "sync";
    const track = el("div", "track"), bar = el("i"); track.append(bar);
    root.append(img, track);
    document.body.prepend(root);
    performance.mark("quiet-picture");
    window.quietDrawn = () => { window.quietDrawn = null; root.remove(); };
    return bar;
  }
  const side = el("div", "side");
  const dark = matchMedia("(prefers-color-scheme: dark)").matches;
  // The sidebar's width as src/sidebar.rs `sidebar_w` clamps it in this window.
  const fits = snap?.v === 1 && snap.dark === dark && Math.abs(snap.dpr - devicePixelRatio) < 0.01 && innerWidth > 640
    && Math.min(800, Math.max(240, innerWidth - 540)) >= snap.side;
  if (fits && !snap.side) side.style.display = "none";
  else if (fits && snap.url) {
    side.classList.add("pic"); side.style.width = `${snap.side}px`;
    // The rows from the top, the account row at the bottom, whatever the window's height.
    const top = el("div"), bottom = el("div");
    for (const [d, pos] of [[top, "top"], [bottom, "bottom"]]) Object.assign(d.style, { backgroundImage: `url(${snap.url})`, backgroundSize: `${snap.side}px ${snap.vh}px`, backgroundPosition: `left ${pos}` });
    top.style.height = `calc(100% - ${snap.foot}px)`; top.style.maxHeight = `${snap.vh - snap.foot}px`; bottom.style.height = `${snap.foot}px`; bottom.style.marginTop = "auto";
    side.append(top, bottom);
  } else {
    const head = el("div", "head"); head.append(el("span"), el("span")); side.append(head);
    const folders = (shell.folders || []).slice(0, 30);
    if (folders.length) for (const f of folders) { const r = el("div", "folder"); r.append(el("span", "name", String(f)), el("i")); side.append(r); }
    else for (const w of [62, 48, 70, 55, 40]) { const g = el("div", "row"); g.append(el("span")); g.lastChild.style.width = `${w}%`; side.append(g); }
    // The account row as src/sidebar.rs draws it: the avatar, the name over the email; 登录 signed out.
    const u = shell.user, who = u?.name || u?.email;
    const foot = el("div", "foot");
    if (who) {
      const av = el("span", "avatar", who.trim().charAt(0).toUpperCase());
      if (typeof u.picture === "string" && u.picture.startsWith("https://")) { const i = el("img"); i.alt = ""; i.src = u.picture; i.onerror = () => i.remove(); av.append(i); }
      const text = el("span", "who"); text.append(el("span", "name", who));
      if (u.name && u.email && u.name !== u.email) text.append(el("span", "email", u.email));
      foot.append(av, text, el("span", "ud"));
    } else if (shell.signin) {
      // Tappable before the editor is up (it can take many seconds to load): where the editor's
      // 登录 goes (src/sidebar.rs), the ways to sign in.
      foot.append(el("span", "person"), el("span", "name", String(shell.signin)));
      foot.classList.add("go"); foot.onclick = () => { location.href = "/?settings=sync"; };
    }
    else foot.append(el("span", "avatar blank"), el("span", "bar"));
    side.append(foot);
  }
  const note = el("div", "note");
  const page = el("div", "page");
  page.append(el("span", "title"));
  for (const w of [92, 86, 95, 60, 0, 88, 91, 74]) { const l = el("span", w ? "line" : "gap"); if (w) l.style.width = `${w}%`; page.append(l); }
  const track = el("div", "track"), bar = el("i");
  track.append(bar);
  note.append(track, page);
  root.append(side, note);
  document.body.prepend(root);
  // Once the editor has drawn its window under it: the sidebar goes at once (its names
  // and the account row over the same ones drawn by the editor would read doubled while
  // fading), the note's grey lines fade off the note.
  window.quietDrawn = () => {
    window.quietDrawn = null;
    side.style.visibility = "hidden";
    root.id = "skeleton-out";
    root.classList.add("out");
    setTimeout(() => root.remove(), 320);
  };
  return bar;
}
