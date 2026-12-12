// Worker "api" (api.quiet.md): the routes of docs/design/cloud-sync.md §3.
// Every route but /v1/status, sign-in and an export's one-time link needs a
// session; libraries and objects are always looked up under the session's
// account, and blobs are kept under `u/<user id>/` in R2, so one account can
// never reach another's. The hourly Cron (`scheduled`) hands due work to the
// accounts' Durable Objects; the `Internal` entrypoint serves the web Worker.

import { WorkerEntrypoint } from "cloudflare:workers";
import { P, decodeBatch, decodeFramed, encodeBatch, encodeFramed, type ChangesFrom, type DeleteAccount, type Head, type HistoryOf, type LinkSignIn, type MoveHead, type NewExport, type EncryptLibrary, type NewLibrary, type Push, type RenameLibrary, type Restore, type Shas, type ClearHistory } from "../../shared/api";
import { acceptable, isKind, isSha, type Kind } from "../../shared/objects";
import { authenticate, emailStart, link, signIn, signInApple, signInEmail, unlink, type Who } from "./auth";
import type { Env } from "./env";
import { ApiError, body, errorResponse, fail, json, newId, now } from "./http";
import { INLINE_BLOB } from "./account";
import { blobKey } from "./jobs";
import { pull } from "./pull";
import * as keys from "./keys";
import type { Moved } from "./library";
import * as ops from "./ops";
import { zoneOf, type Zone } from "./zip";
import { withObjects } from "./blobs";
import * as self from "./selfhost";

export { Account } from "./account";
export { Blobs } from "./blobs";
export { Library } from "./library";
export { Limiter } from "./limiter";

/** The web Worker's way in (a service binding with `entrypoint: "Internal"`); not reachable from the Internet. */
export class Internal extends WorkerEntrypoint<Env> {
  private api = ops.internalApi(this.env);
  signIn(idToken: string, nonce: string | null, deviceName: string, ip: string | null = null) { return this.api.signIn(idToken, nonce, deviceName, ip); }
  signInApple(identityToken: string, code: string | null, nonce: string, name: string, deviceName: string, ip: string | null = null) { return this.api.signInApple(identityToken, code, nonce, name, deviceName, ip); }
  emailStart(email: string, ip: string | null = null) { return this.api.emailStart(email, ip); }
  signInEmail(email: string, code: string, deviceName: string, ip: string | null = null) { return this.api.signInEmail(email, code, deviceName, ip); }
  link(user: string, b: LinkSignIn, nonce: string | null) { return this.api.link(user, b, nonce); }
  unlink(user: string, provider: string) { return this.api.unlink(user, provider); }
  me(user: string) { return this.api.me(user); }
  libraries(user: string) { return this.api.libraries(user); }
  deleteLibrary(user: string, id: string) { return this.api.deleteLibrary(user, id); }
  undeleteLibrary(user: string, id: string) { return this.api.undeleteLibrary(user, id); }
  sessions(user: string, current: string | null) { return this.api.sessions(user, current); }
  revokeSessions(user: string, id: string | null, current: string | null) { return this.api.revokeSessions(user, id, current); }
  deleteAccount(user: string, confirm: string) { return this.api.deleteAccount(user, confirm); }
  startExport(user: string, history: boolean, tz: Zone = null) { return this.api.startExport(user, history, tz); }
  exports(user: string) { return this.api.exports(user); }
  exportStatus(user: string, id: string) { return this.api.exportStatus(user, id); }
  status() { return this.api.status(); }
}

export default {
  async fetch(req: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    withObjects(env);
    const own = self.selfhost(env);
    if (own && req.method === "OPTIONS") return self.preflight(env, req);
    let r: Response;
    try {
      // /v1/status (asked often, before anything else) doesn't wait: one D1 round trip, not three.
      if (own) {
        const status = req.method === "GET" && new URL(req.url).pathname === "/v1/status";
        const m = self.migrate(env);
        self.lazyDue(env, ctx, (e) => m.then(() => ops.due(e)));
        if (status) ctx.waitUntil(m.catch(() => {})); else await m;
      }
      r = own ? await selfRoute(req, env, ctx) : await route(req, env, ctx);
    } catch (e) {
      if (e instanceof ApiError) r = errorResponse(e);
      // A self-hosted server is its owner's alone (no Observability by default): it says what broke.
      else { console.error(e); r = errorResponse(new ApiError("internal", own ? `the server failed: ${e instanceof Error ? e.message : String(e)}` : "something went wrong on our side")); }
    }
    return own ? self.withCors(env, req, hardened(r)) : hardened(r);
  },
  async scheduled(_c: ScheduledController, env: Env, ctx: ExecutionContext) {
    withObjects(env);
    if (self.selfhost(env)) await self.migrate(env);
    ctx.waitUntil(ops.due(env));
  },
} satisfies ExportedHandler<Env>;

/**
 * Every answer is data, never a page: app.quiet.md serves these under its own origin (its /v1),
 * so a file's bytes must not be sniffed into HTML or run there.
 */
function hardened(r: Response): Response {
  if (r.status === 101 || r.webSocket) return r;
  // A self-hosted server's own pages (selfhost.ts) bring their own policy.
  if (r.headers.get("Content-Type")?.startsWith("text/html")) return r;
  const h = new Headers(r.headers);
  h.set("X-Content-Type-Options", "nosniff");
  h.set("Content-Security-Policy", "default-src 'none'; sandbox; frame-ancestors 'none'");
  return new Response(r.body, { status: r.status, statusText: r.statusText, headers: h });
}

/**
 * A self-hosted server (selfhost.ts): its pages, pairing in place of Google and Apple, its own
 * status; then the service's routes as they are, minus the account's sign-ins and deleting it.
 */
async function selfRoute(req: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const url = new URL(req.url), base = url.origin, m = req.method, path = url.pathname.replace(/\/+$/, "") || "/";
  env.PUBLIC_API ||= base;
  if (m === "GET" && path === "/") return self.home(env, base, req);
  if (m === "GET" && path === "/pair") return self.pairPage(req);
  if (m === "POST" && path === "/setup") return self.claim(env, base, req);
  if (m === "POST" && path === "/link") return self.linkFor(env, base, req);
  if (m === "GET" && path === "/v1/status") return json({ ...ops.status(env), mode: "selfhost", server: await self.info(env) });
  if (path === "/v1/auth/google" || path === "/v1/auth/apple" || path.startsWith("/v1/auth/email/") || path.startsWith("/v1/me/sign-ins")) fail("not_found", "this server has no accounts: connect with its key (POST /v1/auth/pair)");
  if (m === "DELETE" && path === "/v1/me") fail("forbidden", "a server of your own has no account to delete; remove the Worker in Cloudflare instead");
  const protocol = Number(req.headers.get(P.headers.protocol) ?? (req.headers.get("Upgrade")?.toLowerCase() === "websocket" ? url.searchParams.get("protocol") : null));
  if (m === "POST" && path === "/v1/auth/pair") {
    if (!(protocol >= 1)) fail("upgrade_required", "update Quiet to keep syncing");
    return json(await self.pair(env, req));
  }
  if (m === "POST" && (path === "/v1/pair" || path === "/v1/selfhost/key")) {
    if (!(protocol >= 1)) fail("upgrade_required", "update Quiet to keep syncing");
    const who = await authenticate(env, req, ctx);
    return json(path === "/v1/pair" ? await self.pairCode(env, base, who.session) : await self.rotate(env, base));
  }
  return route(req, env, ctx);
}

async function route(req: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
  const url = new URL(req.url);
  const parts = url.pathname.split("/").filter(Boolean);
  const m = req.method;
  const is = (method: string, ...path: string[]) => m === method && parts.length === path.length && path.every((p, i) => p === "*" || p === parts[i]);

  if (is("GET", "v1", "status")) return json(ops.status(env));
  // Opened by a browser: no protocol header, no session.
  if (is("GET", "v1", "exports", "*", "*")) return ops.downloadExport(env, ctx, parts[2], parts[3], url.searchParams.get("day"), (req.cf?.timezone as string | undefined) ?? null);
  // A browser's WebSocket can't set headers: the web client says it in the query. Nothing else
  // may: the header is also what no link or form of another site can send.
  const ws = req.headers.get("Upgrade")?.toLowerCase() === "websocket";
  const protocol = Number(req.headers.get(P.headers.protocol) ?? (ws ? url.searchParams.get("protocol") : null));
  if (!(protocol >= 1)) fail("upgrade_required", "update Quiet to keep syncing");
  // An encrypted library only with an app that seals: protocol 3, or 0.2.7 (protocol 2, and the end-to-end
  // encryption 0.2.8 ships). Older ones get upgrade_required ("update Quiet"), never the sealed objects to
  // misread or a plaintext commit to try (cloud-e2ee.md §11).
  const seals = protocol >= 3 || appAtLeast(req.headers.get(P.headers.app), [0, 2, 7]);

  if (is("POST", "v1", "auth", "google")) return json(await signIn(env, req));
  if (is("POST", "v1", "auth", "apple")) return json(await signInApple(env, req));
  if (is("POST", "v1", "auth", "email", "start")) return json(await emailStart(env, req));
  if (is("POST", "v1", "auth", "email", "verify")) return json(await signInEmail(env, req));

  const who = await authenticate(env, req, ctx);
  const account = env.ACCOUNT.get(env.ACCOUNT.idFromName(who.user));
  if (!(await account.take("requests", 1, P.requests_per_minute, 60_000))) fail("rate_limited", "too many requests", { retry_after: 10 });

  if (is("POST", "v1", "auth", "logout")) { await ops.revokeSessions(env, who.user, ops.sessionId(who.session)); return json({}); }
  if (is("GET", "v1", "sessions")) return json({ sessions: await ops.sessionsOf(env, who.user, who.session) });
  if (is("DELETE", "v1", "sessions") && url.searchParams.has("device")) return json(await ops.revokeDevice(env, who.user, url.searchParams.get("device")!, who.session));
  if (is("DELETE", "v1", "sessions")) return json(await ops.revokeSessions(env, who.user, null, who.session));
  if (is("DELETE", "v1", "sessions", "*")) return json(await ops.revokeSessions(env, who.user, parts[2], who.session));
  if (is("GET", "v1", "me")) return json(await ops.me(env, who.user));
  if (is("POST", "v1", "me", "sign-ins")) return json({ sign_ins: await link(env, who.user, await body<LinkSignIn>(req)) });
  if (is("DELETE", "v1", "me", "sign-ins", "*")) return json({ sign_ins: await unlink(env, who.user, parts[3]) });
  // The web deletes the account on its account page, which wants a recent sign-in (§10); not with the cookie alone.
  if (is("DELETE", "v1", "me") && who.web) fail("forbidden", "delete the account on the account page");
  if (is("DELETE", "v1", "me")) { await ops.deleteAccount(env, who.user, (await body<DeleteAccount>(req)).confirm); return json({}, 202); }
  if (is("POST", "v1", "me", "export")) {
    const b = req.headers.get("Content-Length") === "0" ? {} : await body<NewExport>(req).catch(() => ({} as NewExport));
    // The zip's file times in the client's local time (its offset), else where the request came from.
    return json(await ops.startExport(env, who.user, b.history === true, zoneOf(b.tz_offset, req.cf?.timezone)), 202);
  }
  if (is("GET", "v1", "me", "export")) return json({ exports: await ops.exportsOf(env, who.user) });
  if (is("GET", "v1", "me", "export", "*")) return json(await ops.exportStatus(env, who.user, parts[3]));

  if (is("GET", "v1", "libraries")) {
    if (url.searchParams.get("deleted") === "1") return json({ libraries: await ops.deletedLibraries(env, who.user) });
    return json({ libraries: await ops.libraries(env, who.user) });
  }
  if (is("POST", "v1", "libraries")) {
    const b = await body<NewLibrary>(req);
    // An encrypted library (cloud-e2ee.md §7): no name, its sealed `meta` and its key boxes instead.
    const sealed = b.enc === "x1";
    if (b.enc !== undefined && b.enc !== "none" && !sealed) fail("bad_request", "enc");
    if (sealed && (!e2ee(env) || !seals)) fail("upgrade_required", "end-to-end encryption isn't available here");
    const name = sealed ? "" : typeof b.name === "string" ? b.name.trim().slice(0, 255) : "";
    if ((!name && !sealed) || !Number.isSafeInteger(b.format)) fail("bad_request", "name and format");
    // Its key and meta are bound to its id: a device makes the library, then puts them (PUT keys, PATCH meta).
    if (sealed && b.meta !== undefined && !(typeof b.meta === "string" && b.meta.length > 0 && b.meta.length <= 8192)) fail("bad_request", "meta");
    const libKeys = sealed && b.keys !== undefined ? keys.checkLibraryKeys(b.keys) : [];
    if (b.format > P.format) fail("upgrade_required", "the folder's format is newer than the service's");
    const id = newId("l_"), t = now();
    const enc = sealed ? "x1" : "none", meta = sealed ? b.meta ?? null : null;
    await env.DB.prepare("INSERT INTO libraries (id, user_id, name, format, enc, meta, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)").bind(id, who.user, name, b.format, enc, meta, t, t).run();
    if (libKeys.length) await keys.putLibraryKeys(env, id, libKeys);
    return json(ops.library({ id, name, format: b.format, enc, meta, head: null, created_at: t, updated_at: t, bytes: 0, files: 0 }), 201);
  }
  if (is("POST", "v1", "libraries", "*", "undelete")) return json(await ops.undeleteLibrary(env, who.user, parts[2]));
  if (is("POST", "v1", "libraries", "*", "purge")) return json(await ops.purgeLibrary(env, who.user, parts[2]));
  if (is("GET", "v1", "me", "space")) return json(await ops.space(env, who.user));
  if (is("POST", "v1", "me", "space", "pending", "clear")) return json(await ops.clearPending(env, who.user));
  if (parts[0] === "v1" && parts[1] === "libraries" && parts[2]) return inLibrary(req, env, ctx, who, parts[2], parts.slice(3), url, protocol, seals);

  // End-to-end encryption's keys (keys.ts): only with the service's flag on.
  if (parts[0] === "v1" && parts[1] === "keys") {
    if (!e2ee(env)) fail("not_found", "end-to-end encryption isn't available here");
    if (is("GET", "v1", "keys", "log")) return json(await keys.keyLog(env, who.user, Number(url.searchParams.get("after") ?? 0) || 0));
    if (is("POST", "v1", "keys", "log")) return json(await keys.appendKey(env, who.user, req));
    if (is("GET", "v1", "keys", "boxes")) return json(await keys.keyBoxes(env, who.user));
    if (is("PUT", "v1", "keys", "boxes")) return json(await keys.putKeyBoxes(env, who.user, req));
    if (is("GET", "v1", "keys", "pair")) return json(await account.listPairs());
    if (is("POST", "v1", "keys", "pair")) return json(keys.pairAnswer(await account.openPair(newId("p_"), ops.sessionId(who.session))), 201);
    if (is("PUT", "v1", "keys", "pair", "*")) return json(keys.pairAnswer(await account.postPair(parts[3], (await body<{ body: string }>(req))?.body, ops.sessionId(who.session))));
    if (is("GET", "v1", "keys", "pair", "*")) return json(keys.pairAnswer(await account.readPair(parts[3], Number(url.searchParams.get("after") ?? 0) || 0)));
    if (is("DELETE", "v1", "keys", "pair", "*")) { await account.closePair(parts[3], ops.sessionId(who.session)); return json({}); }
  }

  if (is("POST", "v1", "objects", "missing")) {
    const b = await body<Shas>(req);
    const shas = checkShas(b.shas);
    return json({ missing: await account.missing(shas) });
  }
  if (is("POST", "v1", "objects", "upload")) return upload(req, env, who, account);
  if (is("POST", "v1", "objects", "batch")) return batch(env, who, account, checkShas((await body<Shas>(req)).shas));
  if (is("PUT", "v1", "objects", "*")) return putObject(req, env, who, account, parts[2]);
  if (is("GET", "v1", "objects", "*")) return getObject(req, env, who, account, parts[2]);

  return fail("not_found", `no route ${m} ${url.pathname}`);
}

/** A body some callers leave out (older apps' 清除历史版本): empty is `{}`. */
async function optionalBody<T extends object>(req: Request): Promise<T> {
  const text = await req.text();
  if (!text.trim()) return {} as T;
  try { return JSON.parse(text) as T; } catch { return fail("bad_request", "the body isn't JSON"); }
}

function checkShas(shas: unknown): string[] {
  if (!Array.isArray(shas) || shas.length > P.max_shas_per_request || !shas.every(isSha)) fail("bad_request", `shas: up to ${P.max_shas_per_request} ids`);
  return shas as string[];
}

type AccountStub = DurableObjectStub<import("./account").Account>;

async function inLibrary(req: Request, env: Env, ctx: ExecutionContext, who: Who, id: string, rest: string[], url: URL, protocol: number, seals: boolean): Promise<Response> {
  const account = env.ACCOUNT.get(env.ACCOUNT.idFromName(who.user));
  const row = await env.DB.prepare("SELECT * FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NULL").bind(id, who.user).first<any>();
  if (!row) fail("not_found", "no such library");
  // An encrypted library is only for apps that encrypt (cloud-e2ee.md §7): an older one is asked to update.
  const sealed = row.enc === "x1";
  if (sealed && !seals && !(req.method === "GET" && rest.length === 0)) fail("upgrade_required", "update Quiet to keep syncing this folder");
  const lib = env.LIBRARY.get(env.LIBRARY.idFromName(id));
  const m = req.method, r = rest.join("/");
  if (m === "GET" && r === "") return json(ops.library(row));
  if (m === "PATCH" && r === "" && sealed) {
    const b = await body<RenameLibrary>(req);
    if (!(typeof b.meta === "string" && b.meta.length > 0 && b.meta.length <= 8192)) fail("bad_request", "meta");
    await env.DB.prepare("UPDATE libraries SET meta = ?, updated_at = ? WHERE id = ?").bind(b.meta, now(), id).run();
    return json(ops.library({ ...row, meta: b.meta }));
  }
  if (m === "GET" && r === "keys") return json(await keys.libraryKeys(env, id));
  if (m === "PUT" && r === "keys") return json(await keys.putLibraryKeys(env, id, keys.checkLibraryKeys((await body<{ keys: unknown }>(req))?.keys)));
  if (m === "POST" && r === "encrypt") {
    if (!e2ee(env) || !seals) fail("upgrade_required", "end-to-end encryption isn't available here");
    if (sealed) fail("bad_request", "this library is encrypted already");
    const b = await body<EncryptLibrary>(req);
    const commits = Array.isArray(b.commits) ? b.commits : b.commit ? [b.commit] : [];
    // No commits only for a library with nothing in it yet (a device with the keys joining an empty plaintext one).
    if (!(b.expect === null || isSha(b.expect)) || (!commits.length && b.expect !== null) || commits.length > 5000 || !commits.every(isSha)) fail("bad_request", "expect and commits");
    const times = Array.isArray(b.times) && b.times.length === commits.length && b.times.every((x) => Number.isSafeInteger(x)) ? b.times : [];
    if (!(typeof b.meta === "string" && b.meta.length > 0 && b.meta.length <= 8192)) fail("bad_request", "meta");
    const libKeys = keys.checkLibraryKeys(b.keys);
    if (!libKeys.length) fail("bad_request", "keys");
    await keys.putLibraryKeys(env, id, libKeys);
    const res = await lib.encrypt(id, who.user, b.expect, commits, who.device, times);
    if (!res.ok) fail(res.code, res.message, { ...(res.missing ? { missing: res.missing } : {}), ...(res.code === "head_moved" && res.head ? { head: res.head } : {}) });
    const ok = res as { ok: true; head: Head };
    // The plaintext goes (§8): the name now, the objects nothing reaches with the next collection, released at once.
    await env.DB.prepare("UPDATE libraries SET enc = 'x1', meta = ?, name = '', head = ?, seq = ?, updated_at = ? WHERE id = ?").bind(b.meta, ok.head.commit, ok.head.seq, now(), id).run();
    await account.scheduleGc(who.user, 0, true, true);
    // The plaintext paths in D1's version index go in batches; `plaintext_purged_at` once they have.
    ctx.waitUntil(purgeVersions(env, id));
    return json(ok.head);
  }
  if (m === "PATCH" && r === "") {
    const b = await body<RenameLibrary>(req);
    const name = typeof b.name === "string" ? b.name.trim().slice(0, 255) : "";
    if (!name) fail("bad_request", "name");
    await env.DB.prepare("UPDATE libraries SET name = ?, updated_at = ? WHERE id = ?").bind(name, now(), id).run();
    return json(ops.library({ ...row, name }));
  }
  if (m === "DELETE" && r === "") { await ops.deleteLibrary(env, who.user, id); return json({}); }
  if (m === "POST" && r === "history/clear") return json(await ops.clearHistory(env, who.user, id, await optionalBody<ClearHistory>(req)));
  if (m === "GET" && r === "space/files") return json(await ops.spaceFiles(env, who.user, id, url.searchParams));
  if (m === "GET" && r === "head") return json(await lib.head());
  if (m === "POST" && r === "head") {
    const b = await body<MoveHead>(req);
    if (!isSha(b.commit) || !(b.expect === null || isSha(b.expect))) fail("bad_request", "expect and commit");
    return moved(env, ctx, id, await lib.move(id, who.user, b.expect, b.commit, who.device, row.enc));
  }
  // A push in one request: the objects, then the head moved as above.
  if (m === "POST" && r === "commit") {
    const bytes = await requestBytes(req, "a push is at most 32 MB");
    let push: Push, objs: [string, Kind, Uint8Array][];
    try { [push, objs] = decodeFramed<Push>(bytes); } catch { return fail("bad_request", "bad framing"); }
    if (!push || !isSha(push.commit) || !(push.expect === null || isSha(push.expect))) fail("bad_request", "expect and commit");
    await store(env, who, account, objs, bytes.length);
    return moved(env, ctx, id, await lib.move(id, who.user, push.expect, push.commit, who.device, row.enc));
  }
  if (m === "POST" && r === "changes") {
    const b = await body<ChangesFrom>(req);
    if (!b || !(b.from === null || isSha(b.from)) || !(b.to === undefined || b.to === null || isSha(b.to))) fail("bad_request", "from and to");
    const budget = Number.isSafeInteger(b.budget) ? Math.min(Math.max(0, b.budget!), P.max_inline_bytes) : P.max_inline_bytes;
    return changes(env, who, account, await lib.head(), b.from, b.to === undefined ? undefined : b.to, budget);
  }
  if (m === "POST" && r === "restore") {
    const b = await body<Restore>(req);
    if (!isSha(b.commit)) fail("bad_request", "commit");
    const res = await lib.restore(id, who.user, b.commit, who.device, who.device_name || "Quiet");
    if (res.ok && "unchanged" in res) return json(res.head);
    if (res.ok) ctx.waitUntil(env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'restore', ?, ?)").bind(who.user, id, now()).run());
    return moved(env, ctx, id, res as Moved);
  }
  if (m === "GET" && r === "log") {
    const before = Number(url.searchParams.get("before") ?? Number.MAX_SAFE_INTEGER);
    const limit = Math.min(500, Math.max(1, Number(url.searchParams.get("limit") ?? 100)));
    return json({ commits: await lib.log(before, limit) });
  }
  // The path in the body, not the address: addresses go into the Workers logs, file names mustn't (§9).
  // `GET …/history?path=` is gone rather than kept for a while: no released app ever called it.
  if (m === "POST" && r === "history") {
    const path = (await body<HistoryOf>(req)).path;
    if (typeof path !== "string" || !path || path.length > 4096) fail("bad_request", "path");
    return json({ versions: await lib.history(id, who.user, path) });
  }
  if (m === "GET" && r === "live") {
    if (req.headers.get("Upgrade") !== "websocket") fail("bad_request", "expected a WebSocket");
    const u = new URL(req.url);
    u.searchParams.set("device", who.device);
    u.searchParams.set("session", ops.sessionId(who.session));
    return lib.fetch(new Request(u, req));
  }
  return fail("not_found", `no route ${m} ${url.pathname}`);
}

/** The answer to a head move (or a restore): the head, with the indexes catching up after answering. */
function moved(env: Env, ctx: ExecutionContext, id: string, res: Moved): Response {
  if (!res.ok) fail(res.code, res.message, { ...(res.missing ? { missing: res.missing } : {}), ...(res.retry_after ? { retry_after: res.retry_after } : {}), ...(res.code === "head_moved" && res.head ? { head: res.head } : {}) });
  const ok = res as Extract<Moved, { ok: true }>;
  ctx.waitUntil(index(env, id, ok));
  return json(ok.head);
}

/** The libraries row catches up (the history index is written with the log, in the library's Durable Object: versions.ts). */
async function index(env: Env, lib: string, m: Extract<Moved, { ok: true }>) {
  const { head } = m;
  // Only forward: a slower index of an older move never overwrites a newer one.
  await env.DB.prepare("UPDATE libraries SET head = ?, seq = ?, bytes = ?, files = ?, updated_at = ? WHERE id = ? AND seq < ?").bind(head.commit, head.seq, m.bytes, m.files, now(), lib, head.seq).run();
}

/** Whether encrypted libraries are on (cloud-e2ee.md §11). */
const e2ee = (env: Env) => ops.e2eeMode(env) !== "off";

/**
 * Room past the quota while a folder is being encrypted (cloud-e2ee.md §8): the encrypted copy goes up beside the
 * plaintext, which is let go of once the head is swapped, so for a while the folder is there twice. Without this a
 * folder over half the quota could never finish (the copy hit 空间已满, and what went up of it sat as history). The
 * copy's size, about: the plaintext's and a tenth (sealing pads each file), and 32 KB a file (its padding, the trees
 * and commits), for each library with a key made in the last week and still plaintext. Asked only once the quota says no.
 */
async function migratingRoom(env: Env, user: string): Promise<number> {
  const r = await env.DB.prepare(`SELECT COALESCE(SUM(l.bytes), 0) AS bytes, COALESCE(SUM(l.files), 0) AS files FROM libraries l WHERE l.user_id = ? AND l.deleted_at IS NULL AND l.enc = 'none'
      AND EXISTS (SELECT 1 FROM library_keys k WHERE k.library_id = l.id AND k.created_at > ?)`).bind(user, now() - 7 * DAY_MS).first<{ bytes: number; files: number }>();
  return r ? Math.ceil(r.bytes * 1.1) + r.files * 32 * 1024 : 0;
}
const DAY_MS = 86_400_000;

/** No room: 空间已满, and a collection soon that frees what fills it if nothing will use it (Account.refused). */
async function full(account: AccountStub, who: Who): Promise<void> {
  await account.refused(who.user);
  fail("quota_exceeded", "the account's space is full");
}

async function putObject(req: Request, env: Env, who: Who, account: AccountStub, sha: string): Promise<Response> {
  const kind = req.headers.get(P.headers.object);
  if (!isSha(sha) || !isKind(kind)) fail("bad_request", `an object id and ${P.headers.object}`);
  const len = Number(req.headers.get("Content-Length") ?? 0);
  if (len > P.max_request_bytes) fail("too_large", "an object is at most 32 MB");
  const bytes = new Uint8Array(await req.arrayBuffer());
  if (bytes.length > P.max_request_bytes) fail("too_large", "an object is at most 32 MB");
  if (!(await acceptable(kind as Kind, sha, bytes, e2ee(env)))) fail("bad_object", "the object doesn't match its id");
  if (!(await account.take("upload", bytes.length, P.upload_bytes_per_hour, 3_600_000))) fail("rate_limited", "uploading too much at once", { retry_after: 60 });
  if (kind === "blob" && bytes.length > INLINE_BLOB) {
    if (!(await account.reserve(sha, bytes.length)) && !(await account.reserve(sha, bytes.length, await migratingRoom(env, who.user)))) await full(account, who);
    try { await env.OBJECTS.put(blobKey(who.user, sha), bytes); }
    catch (e) { await account.release(sha); throw e; }
    await account.stored(sha);
  } else if (bytes.length > 4 * 1024 * 1024) {
    fail("too_large", "a tree, commit or chunk list is at most 4 MB");
  } else if (!(await account.putSmall(sha, kind as Kind, bytes.buffer as ArrayBuffer)) && !(await account.putSmall(sha, kind as Kind, bytes.buffer as ArrayBuffer, await migratingRoom(env, who.user)))) {
    await full(account, who);
  }
  return json({});
}

async function getObject(req: Request, env: Env, who: Who, account: AccountStub, sha: string): Promise<Response> {
  if (!isSha(sha)) fail("bad_request", "an object id");
  // Trees, commits, chunk lists and small blobs are in the account; bigger blobs in R2.
  const [hit] = await account.getSmall([sha]);
  if (hit) return new Response(hit.bytes, { headers: { [P.headers.object]: hit.kind, "Content-Type": "application/octet-stream", "Cache-Control": "private, max-age=31536000, immutable" } });
  const o = await env.OBJECTS.get(blobKey(who.user, sha));
  if (!o) fail("not_found", "no such object");
  return new Response(o!.body, { headers: { [P.headers.object]: "blob", "Content-Type": "application/octet-stream", "Cache-Control": "private, max-age=31536000, immutable" } });
}

/** Many objects in one response, up to MAX_BATCH_BYTES; what's left out is asked for again. */
async function batch(env: Env, who: Who, account: AccountStub, shas: string[]): Promise<Response> {
  const small = new Map((await account.getSmall(shas)).map((o) => [o.sha, [o.kind, new Uint8Array(o.bytes)] as const]));
  // Each blob is one R2 read; stay well inside a request's subrequest budget. All of them are
  // asked for at once (eight at a time, one after another, a first download of 450 MB waited
  // 13–22 s a request); their sizes say which fit, in order, and those are read together, the
  // rest let go unread (so at most a batch's bytes are held).
  const blobs = shas.filter((s) => !small.has(s)).slice(0, 32);
  const heads = new Map(blobs.map((s) => [s, env.OBJECTS.get(blobKey(who.user, s)).catch(() => null)] as const));
  const take: [string, Kind, Uint8Array | R2ObjectBody][] = [];
  let size = 0;
  for (const s of shas) {
    const got = small.get(s);
    let item: [string, Kind, Uint8Array | R2ObjectBody], n: number;
    if (got) { item = [s, got[0], got[1]]; n = got[1].length; }
    else {
      const h = heads.get(s);
      if (!h) break;
      const o = await h;
      if (!o) continue;
      item = [s, "blob", o]; n = o.size;
    }
    if (size > 0 && size + n > P.max_batch_bytes) break;
    size += n;
    take.push(item);
  }
  const taken = new Set(take.map(([s]) => s));
  for (const [s, h] of heads) if (!taken.has(s)) h.then((o) => o?.body.cancel()).catch(() => {});
  const out: [string, Kind, Uint8Array][] = await Promise.all(take.map(async ([s, k, b]): Promise<[string, Kind, Uint8Array]> => [s, k, b instanceof Uint8Array ? b : new Uint8Array(await b.arrayBuffer())]));
  return new Response(encodeBatch(out), { headers: { "Content-Type": "application/octet-stream" } });
}

/** Many objects in one request, framed as `/objects/batch` answers. */
async function upload(req: Request, env: Env, who: Who, account: AccountStub): Promise<Response> {
  const bytes = await requestBytes(req, "an upload is at most 32 MB");
  let objs: [string, Kind, Uint8Array][];
  try { objs = decodeBatch(bytes); } catch { return fail("bad_request", "bad framing"); }
  await store(env, who, account, objs, bytes.length);
  return json({});
}

async function requestBytes(req: Request, tooLarge: string): Promise<Uint8Array> {
  if (Number(req.headers.get("Content-Length") ?? 0) > P.max_request_bytes) fail("too_large", tooLarge);
  const bytes = new Uint8Array(await req.arrayBuffer());
  if (bytes.length > P.max_request_bytes) fail("too_large", tooLarge);
  return bytes;
}

/**
 * Objects of `/objects/upload` or `/commit`, checked against their ids and
 * stored, all or none against the space; ones already stored only have
 * their grace renewed. `size`: the request's bytes, for the upload limit.
 */
async function store(env: Env, who: Who, account: AccountStub, objs: [string, Kind, Uint8Array][], size: number) {
  if (objs.length > P.max_upload_objects) fail("bad_request", `at most ${P.max_upload_objects} objects`);
  for (const [sha, kind, b] of objs) {
    if (!isSha(sha)) fail("bad_request", "an object id");
    if (kind !== "blob" && b.length > 4 * 1024 * 1024) fail("too_large", "a tree, commit or chunk list is at most 4 MB");
    if (!(await acceptable(kind, sha, b, e2ee(env)))) fail("bad_object", `object ${sha} doesn't match its id`);
  }
  if (!objs.length) return;
  if (!(await account.take("upload", size, P.upload_bytes_per_hour, 3_600_000))) fail("rate_limited", "uploading too much at once", { retry_after: 60 });
  const list = objs.map(([sha, kind, b]) => ({ sha, kind, size: b.length, ...(kind === "blob" && b.length > INLINE_BLOB ? {} : { bytes: b.slice().buffer as ArrayBuffer }) }));
  let r = await account.accept(list);
  if (!r.ok) r = await account.accept(list, await migratingRoom(env, who.user));
  if (!r.ok) await full(account, who);
  const blobs = new Map(objs.map(([s, , b]) => [s, b]));
  await Promise.all(r.put.map((s) => env.OBJECTS.put(blobKey(who.user, s), blobs.get(s)!)));
  if (r.put.length) await account.storedMany(r.put);
}

/**
 * `/changes`: the files that differ from `from` to `to` (undefined: the
 * head), worked out in the account (trees are there, no network); `to`'s
 * commit and new trees; and the new contents of the small files, smallest
 * first, up to `budget` bytes and as many R2 reads as a request may make.
 * Chunked files are never inlined.
 */
async function changes(env: Env, who: Who, account: AccountStub, head: Head, from: string | null, to: string | null | undefined, budget: number): Promise<Response> {
  return new Response(await pull(env, who.user, account, head, from, to, budget), { headers: { "Content-Type": "application/octet-stream" } });
}

/** An encrypted library's plaintext rows in D1's version index (paths, shas, sizes, device names), in batches; then the time they went. */
async function purgeVersions(env: Env, id: string) {
  for (let i = 0; i < 400; i++) {
    const r = await env.DB.prepare("DELETE FROM file_versions WHERE rowid IN (SELECT rowid FROM file_versions WHERE library_id = ? LIMIT 5000)").bind(id).run();
    if (!r.meta.changes) {
      await env.DB.prepare("UPDATE libraries SET plaintext_purged_at = ? WHERE id = ? AND enc = 'x1'").bind(now(), id).run();
      return;
    }
  }
}

/** Whether `Quiet-App` (`<version>/<platform>`) names `min` or later. */
export function appAtLeast(app: string | null, min: number[]): boolean {
  const v = (app ?? "").split("/")[0].split(/[.+-]/).slice(0, 3).map(Number);
  if (v.length < 3 || v.some((n) => !Number.isInteger(n))) return false;
  for (let i = 0; i < 3; i++) if (v[i] !== min[i]) return v[i] > min[i];
  return true;
}
