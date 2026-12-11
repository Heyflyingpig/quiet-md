// The web client's sync worker (docs/design/cloud-sync.md §12), beside the
// editor (src/cloud/web.rs). The engine is the `quiet_web_sync` crate
// (quiet_sync.js), which blocks on synchronous requests here as it blocks on
// HTTP on the desktop; this script gives it what a browser has instead of a
// desktop's: the origin private file system for the copies (each file the
// engine changes is written there, and everything is read back at start),
// timers for when to sync, and a WebSocket per library for other devices.
//
// A first download comes in steps of about three seconds (the engine stops between its batches):
// after each, what came goes into OPFS (a reload goes on from there, fetching nothing twice) and
// to the page (the folder fills as it comes), and the page's edits have their turn. The smaller
// libraries go first, so a big one doesn't keep the others empty; progress goes to the page
// while a step runs.
//
// A server of the person's own (docs/design/cloud-self-host.md §1.3), once connected (`connect`):
// the engine's requests go there across origins with the session as a bearer token, kept in OPFS
// beside the copies (signing out clears it with them), and the live feed offers it as a
// WebSocket subprotocol (`quiet, bearer.<token>`; the server answers `quiet`). Nothing goes
// through quiet.md.
//
// When a library syncs, as on the desktop (src/cloud/runtime.rs): 1.5 s after
// the page's edits stop (at most 30 s after the first); when the live feed says
// another device moved the head (polling every 60 s while it's down); when the
// tab comes forward; hourly; and after a failure, when the engine says.
//
// Memory: the folders' big files (pictures, attachments, anything from BIG up) aren't held here.
// They stay in OPFS, read when the engine asks for one (quietRead, synchronous: FileReaderSync on
// the File last written), and let go of again once written there; the page gets pictures as
// `lazy` and reads those it shows from OPFS itself.
//
// web/build-cloud.sh renames the files by content: the two names below are rewritten with them.

import init, { QuietSync, seed, seed_backed, seed_dir, evict, keychain_seed } from "./quiet_sync.js";
import { fetchAll } from "./ahead.js";

/**
 * A first download's next batches are fetched ahead, AHEAD requests side by side and up to AHEAD_BYTES
 * (8 MB: a notes library's whole first download in one step, a pictures library's batches one at a
 * time, each written before the next is fetched) before each step (the engine's own requests are synchronous, one at a time: about 1.9 MB/s). Each
 * request reaches a Worker of its own on the service, whose storage reads go six at a time, so side
 * by side is what makes a first download fast; the browser sends them over one connection (HTTP/2).
 */
const AHEAD = 6, AHEAD_BYTES = 8 << 20, STALL = 30_000;
const STEP = 3000, QUIET = 1500, MOST = 30_000, POLL = 60_000, FULL = 3_600_000, PING = 45_000, MAX_BACKOFF = 300_000;
/** The copies' folder in OPFS. */
const ROOT = "quiet";
/** This tab's mark beside the browser's id (QuietSync's `tab`): its commits reach the browser's other tabs too. */
const TAB = [...crypto.getRandomValues(new Uint8Array(4))].map((b) => b.toString(16).padStart(2, "0")).join("");

let w = null;            // QuietSync
let opfs = null;         // the OPFS folder, or null where there is none (private windows of some browsers)
let ready = false;       // the page has its files: changes go to it from now on
let account = null;      // {user, usage, libraries}
let signedOut = false;   // no session: the copies here open, nothing syncs
let stale = false;       // the session ended with an account's copies here: they go once the person says (expired())
const libs = new Map();  // id → { first, last, timer, retry, busy, again, ws, backoff, polled }
const queue = [];        // libraries with a first download to go on with, the smallest first
const fetching = new Set(); // libraries the page shows loading until their first step
let stepping = false;    // a step is waiting its turn
let chain = Promise.resolve();
/** Files left in OPFS, not held (`seed_backed` / `evict`): path → File as last written. */
const kept = new Map();
const BIG = 32 * 1024;
/** What may be left there: the folders' files (the engine's own records are small and read often). */
const keepable = (path, len) => len >= BIG && (path.startsWith("/Cloud/") || path.startsWith("/Local/"));

/** The engine's loader for a file left in OPFS (crates/web-sync `load`). */
self.quietRead = (path) => {
  const f = kept.get(path);
  if (!f) return null;
  try { return new Uint8Array(new FileReaderSync().readAsArrayBuffer(f)); }
  catch (e) { console.warn("opfs read", path, e); return null; }
};

// ---- This browser's end-to-end keys (cloud-e2ee.md §6.5): in IndexedDB, each sealed (AES-GCM, the
// account name as associated data) with a key WebCrypto made unexportable, kept beside them; opened
// into the engine before it reads them (keychain_seed), each change sealed and kept (quietKeep).
// Signing out deletes the database (here, and from the page: src/cloud/web.rs).

const KEYS_DB = "quiet-keys";
let keysDb = null, wrapKey = null, keeping = Promise.resolve();
const idbReq = (r) => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error); });
function keysStore(name, mode) { return keysDb.transaction(name, mode).objectStore(name); }

async function loadKeys() {
  try {
    const open = indexedDB.open(KEYS_DB, 1);
    open.onupgradeneeded = () => { open.result.createObjectStore("wrap"); open.result.createObjectStore("keys"); };
    keysDb = await idbReq(open);
    wrapKey = await idbReq(keysStore("wrap", "readonly").get("k"));
    if (!wrapKey) {
      wrapKey = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
      await idbReq(keysStore("wrap", "readwrite").put(wrapKey, "k"));
    }
    const names = await idbReq(keysStore("keys", "readonly").getAllKeys());
    for (const account of names) {
      const v = await idbReq(keysStore("keys", "readonly").get(account));
      try {
        const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: v.iv, additionalData: new TextEncoder().encode(account) }, wrapKey, v.data);
        keychain_seed(account, new TextDecoder().decode(plain));
      } catch (e) { console.warn("a kept key doesn't open", account, e); }
    }
  } catch (e) { console.warn("no IndexedDB: this browser's keys last until the tab closes", e); keysDb = null; }
}

self.quietKeep = (account, value) => {
  if (!keysDb) return;
  keeping = keeping.then(async () => {
    if (value == null) return idbReq(keysStore("keys", "readwrite").delete(account));
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const data = await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: new TextEncoder().encode(account) }, wrapKey, new TextEncoder().encode(value));
    return idbReq(keysStore("keys", "readwrite").put({ iv, data }, account));
  }).catch((e) => console.warn("keeping a key", e));
};

/** One thing at a time: wasm calls block, OPFS writes wait their turn. */
const later = (f) => (chain = chain.then(f).catch((e) => { console.error(e); }));

onmessage = (e) => later(() => handle(e.data));

function post(m, transfer = []) { postMessage(m, transfer); }

function deviceName() {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "Browser";
  const os = /iPhone|iPad/.test(ua) ? "iOS" : /Android/.test(ua) ? "Android" : /Mac OS X/.test(ua) ? "macOS" : /Windows/.test(ua) ? "Windows" : /Linux/.test(ua) ? "Linux" : "";
  return os ? `${browser} on ${os}` : browser;
}

// ---- OPFS: a file per file, at the same path.

async function folderOf(path, create) {
  let d = opfs;
  const parts = path.split("/").filter(Boolean);
  const name = parts.pop();
  for (const p of parts) d = await d.getDirectoryHandle(p, { create });
  return [d, name];
}

/** Every file kept in OPFS back into memory, but the big ones: those are only listed (`kept`). */
async function loadAll(dir = opfs, prefix = "") {
  let n = 0;
  for await (const [name, h] of dir.entries()) {
    const path = `${prefix}/${name}`;
    if (h.kind === "directory") { seed_dir(path); n += await loadAll(h, path); continue; }
    const f = await h.getFile();
    if (keepable(path, f.size)) { kept.set(path, f); seed_backed(path, f.size, f.lastModified); }
    else seed(path, new Uint8Array(await f.arrayBuffer()), f.lastModified);
    n++;
  }
  return n;
}

async function writeFile(path, bytes) {
  const [d, name] = await folderOf(path, true);
  const f = await d.getFileHandle(name, { create: true });
  // A worker's synchronous handle: in every browser that has OPFS (createWritable came later to Safari).
  const h = await f.createSyncAccessHandle();
  try { h.truncate(0); h.write(bytes, { at: 0 }); h.flush(); } finally { h.close(); }
  return f.getFile();
}

/** `path` was just written (`file`, `len` bytes): a big one is let go of here. */
function written(path, file, len) {
  if (keepable(path, len)) { kept.set(path, file); if (!evict(path, len)) kept.delete(path); }
  else kept.delete(path);
}

/** `path` (a file or a folder) is gone from OPFS. */
function unkept(path) {
  for (const k of [...kept.keys()]) if (k === path || k.startsWith(path + "/")) kept.delete(k);
}

async function removePath(path) {
  try { const [d, name] = await folderOf(path, false); await d.removeEntry(name, { recursive: true }); }
  catch (e) { if (e.name !== "NotFoundError" && e.name !== "TypeMismatchError") throw e; }
}

/** What the engine changed: into OPFS, and to the page what it should have. */
async function flush() {
  const t = w.take(!!opfs);
  if (opfs) for (const f of t.persist) {
    try {
      if (f.dir) await folderOf(f.path + "/x", true);
      else if (f.bytes) written(f.path, await writeFile(f.path, f.bytes), f.bytes.length);
      else { await removePath(f.path); unkept(f.path); }
    } catch (e) { console.warn("opfs", f.path, e); }
  }
  if (ready && t.page.length) sendFiles(t.page);
}

function sendFiles(files) {
  // In batches, so a big download doesn't hold everything twice at once.
  for (let i = 0; i < files.length; i += 200) {
    const batch = files.slice(i, i + 200);
    post({ t: "files", files: batch }, batch.filter((f) => f.bytes).map((f) => f.bytes.buffer));
  }
}

function status(extra = {}) {
  post({ t: "status", states: w.states(), opened: w.opened(), listed: w.listed(), ...(account ? { user: JSON.stringify(account.user), usage: JSON.stringify(account.usage), libraries: JSON.stringify(account.libraries) } : {}), ...extra });
}

// ---- Messages from the page.

async function handle(m) {
  switch (m.t) {
    case "hello": return start(m.library);
    case "edits": {
      w.apply(m.files);
      await flush();
      const touched = new Set();
      for (const f of m.files) for (const o of JSON.parse(w.opened())) if (f.path.startsWith(o.path + "/")) touched.add(o.id);
      for (const id of touched) edited(id);
      return;
    }
    case "ack": return w.ack(m.gen);
    case "now": for (const id of ids(m.id)) await sync(id, false); return;
    case "focus": for (const id of ids()) await sync(id, false); if (unlock?.state === "error") await checkKeys(); return refreshAccount();
    case "account": return refreshAccount();
    case "keys": clearTimeout(askTimer); return checkKeys();
    case "recover": {
      // 用恢复码找回: let in by the recovery code (or the recovery password), no other device needed.
      if (signedOut || !account) return post({ t: "recovered", error: "sign in" });
      clearTimeout(askTimer);
      const k = JSON.parse(w.recover(m.text, !!m.password));
      post({ t: "recovered", error: k.error ? k.error.message : null });
      return k.error ? checkKeys() : onKeys(k);
    }
    case "open": return openLibrary(m.library, m.made ? JSON.parse(m.made) : null);
    case "close": {
      const s = libs.get(m.id); if (s) { stopLive(s); clearTimeout(s.timer); clearTimeout(s.retry); libs.delete(m.id); }
      unqueue(m.id);
      w.close(m.id); await flush(); return status();
    }
    case "sign_out": return forget();
    case "export_unsynced": {
      // A worker can make the link; the page follows it.
      const url = URL.createObjectURL(new Blob([w.unsynced_zip()], { type: "application/zip" }));
      // named by the day where the person is, not in UTC
      const d = new Date(), day = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
      return post({ t: "download", url, name: `Quiet — not uploaded ${day}.zip` });
    }
    case "req": return request(m);
    case "rename": {
      // The page has renamed the folder already (and sends what it writes there from now on).
      const r = JSON.parse(w.rename(m.id, m.to, m.name));
      if (r.error) { console.warn("rename", m.id, r.error.message); return; }
      await moveKept(r.from, r.to);
      post({ t: "renamed", id: m.id, from: r.from, to: r.to });
      return status();
    }
  }
}

/**
 * A library's folder moved (`from` → `to`) here in memory: its copy in OPFS moves too, written at
 * the new place before the old goes (a big file is read from the old one meanwhile).
 */
async function moveKept(from, to) {
  if (!opfs || from === to) return;
  for (const [k, f] of [...kept]) if (k.startsWith(from + "/")) kept.set(to + k.slice(from.length), f);
  for (const d of w.dirs_under(to)) { try { await folderOf(d + "/x", true); } catch (e) { console.warn("opfs", d, e); } }
  for (const p of w.files_under(to)) {
    const bytes = w.file(p);
    if (!bytes) continue;
    try { written(p, await writeFile(p, bytes), bytes.length); } catch (e) { console.warn("opfs", p, e); }
  }
  await removePath(from);
  for (const k of [...kept.keys()]) if (k === from || k.startsWith(from + "/")) kept.delete(k);
}

/** Libraries renamed elsewhere (the account's list says another name): their folders here follow. */
async function followNames() {
  if (!account) return;
  for (const m of JSON.parse(w.follow_names(JSON.stringify(account.libraries)))) {
    await moveKept(m.from, m.to);
    if (ready) post({ t: "renamed", id: m.id, from: m.from, to: m.to });
  }
}

const ids = (id) => (id ? [id] : [...libs.keys()]);

/** Every copy here goes (signing out, on a shared computer); the page then ends the session and starts over. */
async function forget() {
  clearTimeout(askTimer);
  for (const s of libs.values()) { stopLive(s); clearTimeout(s.timer); clearTimeout(s.retry); }
  libs.clear();
  queue.length = 0;
  w.forget_all();
  w.take(false);
  kept.clear();
  // All of it but this browser's device id: signed in again, it is the same device, not one more
  // in every folder's metadata (as a computer stays one across signing out).
  if (opfs) { try { await clearExcept(opfs, "", w.device_file); } catch (e) { console.warn("opfs clear", e); } }
  await keeping;
  if (keysDb) { keysDb.close(); keysDb = null; }
  try { await idbReq(indexedDB.deleteDatabase(KEYS_DB)); } catch (e) { console.warn("keys clear", e); }
  return post({ t: "forgotten" });
}

/** Everything under `dir` (at `prefix`) goes but the file at `keep` and the folders on its way. */
async function clearExcept(dir, prefix, keep) {
  const entries = [];
  for await (const e of dir.entries()) entries.push(e);
  for (const [name, h] of entries) {
    const path = `${prefix}/${name}`;
    if (path === keep) continue;
    if (h.kind === "directory" && keep.startsWith(path + "/")) await clearExcept(h, path, keep);
    else await dir.removeEntry(name, { recursive: true });
  }
}

/**
 * The service said the session is over (cloud-security-review.md D1: signed out elsewhere, run
 * out, or the account deleted) while this browser holds an account's copies: they go too, but
 * not what hasn't reached the cloud before the person has had the chance to keep it (the page
 * asks: sign in again, download those files, or clear). Only on the service's answer, never
 * offline. A browser that was never signed in keeps its own folders.
 */
async function expired() {
  signedOut = true;
  if (stale) return;
  for (const s of libs.values()) { stopLive(s); clearTimeout(s.timer); clearTimeout(s.retry); }
  if (!w.had_account) return post({ t: "signed_out" });
  stale = true;
  const left = JSON.parse(w.unsynced());
  if (!left.length) return forget();
  post({ t: "signed_out" });
  post({ t: "stale", files: left });
}

async function request(m) {
  const reply = (ok, value, error) => post({ t: "res", id: m.id, ok, value, error }, value instanceof Uint8Array ? [value.buffer] : []);
  try {
    const [a, b, c] = m.args;
    let value;
    if (m.op === "history") { value = w.history(a, b); const v = JSON.parse(value); if (v.error) throw new Error(v.error.message); }
    else if (m.op === "version") value = w.version(a, b);
    else if (m.op === "version_at") value = w.version_at(a, b, c);
    else if (m.op === "connect") {
      // Kept in OPFS before the page starts over on the server.
      const r = JSON.parse(w.connect(a)); if (r.error) throw new Error(JSON.stringify(r.error));
      await flush(); value = r.base;
    }
    else if (m.op === "remove") {
      const r = JSON.parse(w.remove(a)); if (r.error) throw new Error(r.error.message);
      const s = libs.get(a); if (s) { stopLive(s); libs.delete(a); }
      unqueue(a);
      await flush(); await refreshAccount(); status(); value = true;
    } else throw new Error(`no such request ${m.op}`);
    reply(true, value);
  } catch (e) { reply(false, undefined, String(e.message ?? e)); }
}

// ---- Start: the copies from OPFS, who is signed in, the libraries to open.

async function start(requested) {
  await init({ module_or_path: new URL("./quiet_sync_bg.wasm", import.meta.url) });
  let n = 0;
  try {
    const root = await navigator.storage.getDirectory();
    opfs = await root.getDirectoryHandle(ROOT, { create: true });
    // Ask to keep the copies when the browser is short of space.
    navigator.storage.persist?.().catch(() => {});
    n = await loadAll();
  } catch (e) { console.warn("no OPFS: folders are kept in memory only", e); opfs = null; }
  await loadKeys();
  w = new QuietSync(location.origin, deviceName(), TAB);
  // A library's folder left behind by an older build (removed from the cloud, the page's late writes kept) goes.
  w.tidy();
  // With copies here, the window opens on them at once; who is signed in comes after.
  if (n) open_window(true);
  const b = JSON.parse(w.boot());
  if (b.error) {
    // Signed out: the app opens on what is here (folders of this browser, the guides) and syncs
    // nothing until signing in. Offline: the same, catching up later.
    if (b.error.kind === "auth") signedOut = true;
    else if (b.error.kind !== "offline") return post({ t: "fatal", message: `Your folders couldn't be loaded: ${b.error.message}` });
  } else { account = { user: b.user, usage: b.usage, libraries: b.libraries }; await followNames(); }
  // What to open: the library asked for; with nothing open yet, every library.
  const opened = JSON.parse(w.opened());
  const want = account ? (requested ? account.libraries.filter((l) => l.id === requested) : opened.length ? [] : account.libraries) : [];
  const fresh = [];
  for (const l of want) {
    if (opened.some((o) => o.id === l.id)) continue;
    const r = JSON.parse(w.open(JSON.stringify(l)));
    if (r.opened) fresh.push(r.opened);
  }
  await flush();
  // The window opens before a new library has come down: it shows that one loading.
  if (fresh.length) post({ t: "fetching", ids: fresh.map((o) => o.id) });
  if (!ready) open_window(false);
  else status(signedOut ? { signed_out: true } : {});
  if (signedOut) return expired();
  for (const o of fresh) fetching.add(o.id);
  // Each library's first sync a step at a time, the smallest first (enqueue sorts them).
  for (const o of JSON.parse(w.opened())) { live(o.id, lib(o.id)); enqueue(o.id); }
  later(checkKeys);
  setInterval(() => later(async () => { for (const id of libs.keys()) await sync(id, false); }), FULL);
}

/** The page gets every file (pictures as `lazy`: it reads those from OPFS) and opens its window; `early`: before asking who is signed in. */
function open_window(early) {
  sendFiles(w.all(!!opfs));
  post({ t: "ready", early, signed_out: signedOut, user: account ? JSON.stringify(account.user) : null, usage: account ? JSON.stringify(account.usage) : null, libraries: account ? JSON.stringify(account.libraries) : null, opened: w.opened(), listed: w.listed(), states: w.states(), device: JSON.stringify({ id: w.device_id, name: w.device_name }), server: server() });
  ready = true;
}

/** A server of the person's own, for the page's own calls (`{base, token}`); null for Quiet's service. */
const server = () => (w.own ? JSON.stringify({ base: w.base, token: w.token ?? "" }) : null);

/** `made`: a library the page just made (POST /v1/libraries), not in the account's list yet. */
async function openLibrary(id, made) {
  if (made && account && !account.libraries.some((x) => x.id === made.id)) account.libraries.push(made);
  const l = account?.libraries.find((x) => x.id === id);
  if (!l) return;
  const r = JSON.parse(w.open(JSON.stringify(l)));
  if (!r.opened) return;
  status();
  live(l.id, lib(l.id));
  enqueue(l.id);
}

async function refreshAccount() {
  const a = JSON.parse(w.account());
  if (a.error) { if (a.error.kind === "auth") await expired(); return; }
  account = { ...(account ?? {}), usage: a.usage, libraries: a.libraries };
  await followNames();
  status();
}

// ---- Let in to the account's encrypted folders (cloud-e2ee.md §6.3): with nothing kept here, the
// browser asks the account's devices (they show 允许 and four digits, as the page does; a phone can
// scan the page's code to get there); looked at every ASK ms until one lets it in. Then the
// encrypted folders that waited open, and those open sync again.

const ASK = 2000, ASK_AGAIN = 15_000;
let unlock = null, askTimer = 0;

async function checkKeys() { if (!signedOut && account) onKeys(JSON.parse(w.keys())); }
async function askStep() { if (!signedOut && account) onKeys(JSON.parse(w.ask_step())); }

function onKeys(k) {
  clearTimeout(askTimer);
  const was = unlock?.state;
  unlock = k.error ? { state: "error", kind: k.error.kind, message: k.error.message } : k;
  post({ t: "e2ee", unlock: JSON.stringify(unlock) });
  if (k.error) { if (k.error.kind === "auth") return later(expired); askTimer = setTimeout(() => later(checkKeys), ASK_AGAIN); return; }
  if (k.state === "asking") askTimer = setTimeout(() => later(askStep), ASK);
  // No device on the account has keys yet: asked again once one may have (the person opens an app).
  if (k.state === "needs_app") askTimer = setTimeout(() => later(checkKeys), ASK_AGAIN);
  if (k.state === "ready" && was && was !== "ready") later(letIn);
}

async function letIn() {
  await refreshAccount();
  for (const o of JSON.parse(w.open_waiting(JSON.stringify(account?.libraries ?? [])))) { fetching.add(o.id); post({ t: "fetching", ids: [o.id] }); live(o.id, lib(o.id)); enqueue(o.id); }
  status();
  for (const id of libs.keys()) await sync(id, false);
}

// ---- When to sync.

function lib(id) {
  let s = libs.get(id);
  if (!s) libs.set(id, (s = { first: 0, last: 0, timer: 0, retry: 0, ws: null, backoff: 1000, polled: 0, closing: false }));
  return s;
}

function edited(id) {
  const s = lib(id), now = Date.now();
  if (!s.first) s.first = now;
  s.last = now;
  clearTimeout(s.timer);
  s.timer = setTimeout(() => later(() => sync(id, true)), Math.max(0, Math.min(s.last + QUIET, s.first + MOST) - now));
}

/**
 * One sync of `id`; `edit`: only edits here since the last (the head is taken to be where it was).
 * A first download stops after a step (`more`): it is queued to go on, after the smaller libraries'.
 */
async function sync(id, edit, quiet = false) {
  if (signedOut) return;
  const s = lib(id);
  clearTimeout(s.timer); clearTimeout(s.retry);
  s.first = s.last = 0;
  if (!edit) await ahead(id);
  const r = JSON.parse(w.sync(id, edit, STEP, (state) => post({ t: "state", id, state })));
  await flush();
  if (fetching.delete(id)) post({ t: "fetched", id });
  if (r.signed_out) return expired();
  // Removed on another device: the engine let this browser's keys go; it asks to be let in again.
  if (unlock?.state === "ready" && !w.has_keys) { unlock = null; later(checkKeys); }
  if (r.more) enqueue(id);
  if (r.retry_in != null) s.retry = setTimeout(() => later(() => sync(id, false)), Math.max(1000, r.retry_in));
  if (!quiet || ready) status();
  return r;
}

/**
 * Fetches a first download's next files ahead (QuietSync.ahead): AHEAD requests at a time, each
 * answer kept for the engine's next step (take_ahead). Whatever fails is left to the engine, which
 * fetches what it doesn't find, as before; a library that has synced has nothing to fetch ahead.
 */
async function ahead(id) {
  let plan;
  try { plan = JSON.parse(w.ahead(id, AHEAD_BYTES)); } catch { return; }
  if (!plan.groups?.length) return;
  const queue = plan.groups.slice();
  const one = async () => {
    for (let g; (g = queue.shift()); ) {
      try {
        // Given up after STALL without a byte (a stalled request would hold the whole step up).
        const body = await fetchAll(plan.url, { method: "POST", headers: plan.headers, body: JSON.stringify({ shas: g }) }, STALL);
        if (!body || w.take_ahead(body) < 0) return;
      } catch { return; }
    }
  };
  await Promise.all(Array.from({ length: Math.min(AHEAD, queue.length) }, one));
}

const size = (id) => account?.libraries.find((l) => l.id === id)?.bytes ?? 0;

function enqueue(id) {
  if (!queue.includes(id)) { queue.push(id); queue.sort((a, b) => size(a) - size(b)); }
  if (stepping) return;
  stepping = true;
  later(async () => {
    stepping = false;
    const next = queue.shift();
    if (next && libs.has(next)) await sync(next, false);
    if (queue.length) enqueue(queue[0]);
  });
}

function unqueue(id) { const i = queue.indexOf(id); if (i >= 0) queue.splice(i, 1); fetching.delete(id); }

// ---- Other devices: the live feed (same origin, so the cookie goes along; a server of one's own
// takes the token as a subprotocol, a browser's WebSocket having no headers of its own).

function live(id, s) {
  // Signed out (a feed closed with 4401 comes back to this): nothing to come back to.
  if (s.ws || !libs.has(id) || signedOut) return;
  const url = `${w.base.replace(/^http/, "ws")}/v1/libraries/${id}/live?protocol=${w.protocol}&device=${encodeURIComponent(`${w.device_id}-${TAB}`)}`;
  const token = w.token;
  const ws = token ? new WebSocket(url, ["quiet", `bearer.${token}`]) : new WebSocket(url);
  s.ws = ws;
  let ping = 0, opened = false;
  ws.onopen = () => { opened = true; s.backoff = 1000; ping = setInterval(() => { try { ws.send(JSON.stringify({ type: "ping" })); } catch {} }, PING); };
  ws.onmessage = (e) => { try { if (JSON.parse(e.data).type === "head") later(() => sync(id, false)); } catch {} };
  ws.onclose = (e) => {
    clearInterval(ping);
    if (s.ws !== ws) return;
    s.ws = null;
    if (!libs.has(id) || s.closing) return;
    // Signed out on another device (the service closes the feed with 4401), or refused coming
    // back: asked at once whether the session still holds, rather than at the next poll.
    if (e.code === 4401 || !opened) later(refreshAccount);
    // Down: poll the head meanwhile, and come back later.
    const poll = setInterval(() => later(() => (signedOut ? clearInterval(poll) : sync(id, false))), POLL);
    setTimeout(() => { clearInterval(poll); live(id, s); }, s.backoff);
    s.backoff = Math.min(s.backoff * 2, MAX_BACKOFF);
  };
}

function stopLive(s) { s.closing = true; if (s.ws) { const ws = s.ws; s.ws = null; ws.close(); } }
