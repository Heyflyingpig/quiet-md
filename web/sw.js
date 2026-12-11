// The web client's service worker (docs/design/cloud-sync.md §12), at app.quiet.md/sw.js:
// a visit after the first opens at once, and offline, from what is kept here.
//
// - The page (`/`, the client, signed in or not) comes from here and is asked for again
//   behind it: the next visit has the one now on the site. When the site answers with
//   anything but the client (not built there), the kept page goes.
// - Its files (/a/ and /z/, named by content) come from here, or once from the site and then here.
//   A new build is a new copy of this script (web/build-cloud.sh writes BUILD and FILES):
//   it takes them while this one serves, and takes over once no tab uses the old one.
// - A file opened in a tab of its own (a PDF, a picture) is at /view/<when>-<n>/<its name>, put
//   in "quiet-view" by the page (src/web.rs `kept_for_view`): the tab and the PDF viewer show
//   the name, not a blob link's UUID. Kept half an hour, as the blob link was.
// - Nothing else is touched: the service (/v1), signing in, the account page, other sites.
const BUILD = "__BUILD__";
const FILES = __FILES__;
// The editor's two builds (with WebGL2, or WebGPU only): web/boot.js registers this as
// sw.js?editor=webgpu|gl, and the one it takes is kept with FILES.
const EDITORS = __EDITORS__;
const EDITOR = EDITORS[new URL(location.href).searchParams.get("editor")] || EDITORS.gl;
const SHELL = "quiet-shell", KEEP = `quiet-a-${BUILD}`;

self.addEventListener("install", (e) => {
  // From the browser's cache when the page has just downloaded them (this runs after it has),
  // and the page itself, so the next visit opens from here too.
  e.waitUntil(Promise.all([
    caches.open(KEEP).then((c) => Promise.all([...FILES, ...EDITOR].map(async (f) => {
      if (await c.match(f)) return;
      const r = await fetch(f);
      if (r.ok) await c.put(f, r);
    }))),
    caches.open(SHELL).then(async (c) => {
      const r = await fetch("/", { cache: "no-store" });
      if (r.ok && r.headers.get("X-Quiet-Shell")) await c.put("/", r);
    }).catch(() => {}),
  ]));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(caches.keys().then((ks) => Promise.all(ks.filter((k) => k.startsWith("quiet-a-") && k !== KEEP).map((k) => caches.delete(k)))));
});

self.addEventListener("fetch", (e) => {
  const r = e.request, u = new URL(r.url);
  if (u.origin !== location.origin || r.method !== "GET") return;
  // The page itself; one with a message or an error on it is the site's start page.
  if (r.mode === "navigate" && u.pathname === "/" && !["msg", "error", "next"].some((k) => u.searchParams.has(k))) return e.respondWith(page(e));
  if (u.pathname.startsWith("/a/") || u.pathname.startsWith("/z/")) return e.respondWith(file(e));
  if (u.pathname.startsWith("/view/")) return e.respondWith(view(e));
});

const VIEW = "quiet-view", VIEW_KEPT = 30 * 60 * 1000;

async function view(e) {
  const c = await caches.open(VIEW);
  // older ones go (their <when> is the first part of the path)
  e.waitUntil(c.keys().then((ks) => Promise.all(ks.filter((k) => Date.now() - parseInt(new URL(k.url).pathname.split("/")[2], 10) > VIEW_KEPT).map((k) => c.delete(k)))));
  return (await c.match(e.request)) || new Response("This file is no longer open here: open it again from Quiet.", { status: 404, headers: { "Content-Type": "text/plain; charset=utf-8" } });
}

async function page(e) {
  const c = await caches.open(SHELL);
  const kept = await c.match("/");
  const fresh = fetch(e.request).then(async (r) => {
    if (r.ok && r.headers.get("X-Quiet-Shell")) await c.put("/", r.clone());
    else if (r.status < 500) await c.delete("/");
    return r;
  });
  if (!kept) return fresh;
  e.waitUntil(fresh.catch(() => {}));
  return kept;
}

async function file(e) {
  const kept = await caches.match(e.request);
  if (kept) return kept;
  const r = await fetch(e.request);
  if (r.ok) { const copy = r.clone(); e.waitUntil(caches.open(KEEP).then((c) => c.put(e.request, copy))); }
  return r;
}
