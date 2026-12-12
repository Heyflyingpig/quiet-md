// Account-level operations, shared by the HTTP routes (index.ts) and the
// web Worker, which reaches them over a service binding (Internal) with the
// user id of its own cookie session. Every query is scoped by that user id.

import { revoke } from "./apple";
import { P, type AppleSignIn, type DeletedLibrary, type LibrarySpace, type Space, type SpaceFiles, type ClearHistory, type Export, type LinkSignIn, type Library as LibraryBody, type Me, type Revoked, type Session, type EmailSent, type SignInMethod, type SignedIn, type Status } from "../../shared/api";
import { link, signInAppleWith, signInEmailWith, signInWith, signInsOf, unlink } from "./auth";
import * as email from "./email";
import type { Env } from "./env";
import { ApiError, fail, newId, now, sha256hex } from "./http";
import { limitSignIn } from "./limiter";
import type { Zone } from "./zip";

const DAY = 86_400_000;
/** How long a deleted library can be brought back (§0.2). */
export const UNDELETE_DAYS = 30;
/** Exports a person may start in a day. */
const EXPORTS_PER_DAY = 5;

export function library(r: any): LibraryBody {
  const out: LibraryBody = { id: r.id, name: r.name, format: r.format, head: r.head ?? null, created: r.created_at, updated: r.updated_at, bytes: r.bytes ?? 0, files: r.files ?? 0 };
  // Only for an encrypted library: a plaintext one reads as before.
  if (r.enc && r.enc !== "none") Object.assign(out, { enc: r.enc, meta: r.meta ?? null, plaintext_purged: r.plaintext_purged_at ?? null });
  return out;
}

const account = (env: Env, user: string) => env.ACCOUNT.get(env.ACCOUNT.idFromName(user));

export async function me(env: Env, user: string): Promise<Me> {
  const u = await env.DB.prepare("SELECT id, email, name, picture, plan FROM users WHERE id = ? AND deleted_at IS NULL").bind(user).first<any>();
  if (!u) fail("not_found", "no such account");
  return {
    user: { id: u.id, email: u.email, name: u.name, picture: u.picture ?? null, plan: u.plan },
    usage: await account(env, user).usage(),
    limits: { max_file_bytes: P.max_file_bytes, max_files_per_library: P.max_files_per_library, upload_bytes_per_hour: P.upload_bytes_per_hour },
    sign_ins: await signInsOf(env, user),
  };
}

export async function libraries(env: Env, user: string): Promise<LibraryBody[]> {
  const rows = await env.DB.prepare("SELECT * FROM libraries WHERE user_id = ? AND deleted_at IS NULL ORDER BY created_at").bind(user).all<any>();
  return rows.results.map(library);
}

export async function deletedLibraries(env: Env, user: string): Promise<DeletedLibrary[]> {
  const rows = await env.DB.prepare("SELECT * FROM libraries WHERE user_id = ? AND deleted_at IS NOT NULL AND deleted_at > ? ORDER BY deleted_at DESC").bind(user, now() - UNDELETE_DAYS * DAY).all<any>();
  return rows.results.map((r) => ({ ...library(r), deleted: r.deleted_at, purge_at: r.deleted_at + UNDELETE_DAYS * DAY }));
}

/** Restorable for 30 days; removed for good by the hourly Cron after that. */
export async function deleteLibrary(env: Env, user: string, id: string) {
  const r = await env.DB.prepare("UPDATE libraries SET deleted_at = ? WHERE id = ? AND user_id = ? AND deleted_at IS NULL").bind(now(), id, user).run();
  if (!r.meta.changes) fail("not_found", "no such library");
  await releasePending(env, user);
}

/**
 * A folder deleted (or deleted for good): 未完成的上传 go within minutes, not after their week. A first upload that
 * never finished, the folder gone, had no other way out: it held the space, so nothing else could go up either.
 * Not while another folder is being encrypted: its encrypted copy is on its way up and no commit reaches it yet.
 */
async function releasePending(env: Env, user: string) {
  const migrating = await env.DB.prepare(`SELECT 1 FROM libraries l WHERE l.user_id = ? AND l.deleted_at IS NULL AND l.enc = 'none'
      AND EXISTS (SELECT 1 FROM library_keys k WHERE k.library_id = l.id AND k.created_at > ?)`).bind(user, now() - 7 * DAY).first();
  if (!migrating) await account(env, user).scheduleGc(user, 0, true, true, true);
}

/** 清除 未完成的上传 (云端空间): asked for, so even while a folder is being encrypted (it sends its copy again). */
export async function clearPending(env: Env, user: string): Promise<Space> {
  await env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'clear_pending', '', ?)").bind(user, now()).run();
  await account(env, user).scheduleGc(user, 0, true, true, true);
  return space(env, user);
}

export async function undeleteLibrary(env: Env, user: string, id: string): Promise<LibraryBody> {
  const row = await env.DB.prepare("SELECT * FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL AND deleted_at > ?").bind(id, user, now() - UNDELETE_DAYS * DAY).first<any>();
  if (!row) fail("not_found", "no deleted library with that id in the last 30 days");
  await env.DB.prepare("UPDATE libraries SET deleted_at = NULL WHERE id = ? AND user_id = ?").bind(id, user).run();
  return library(row);
}

/**
 * Deleting the account (§5.5): every session ends now and the account is
 * marked; its Durable Object then removes all of it in the background.
 */
// ---- 管理空间 (Settings › Sync): where the space goes, and letting go of it

/** A folder's figures: its history index is in its Durable Object (versions.ts). */
async function librarySpace(env: Env, user: string, l: { id: string; name: string; deleted_at: number | null }): Promise<LibrarySpace> {
  const f = await env.LIBRARY.get(env.LIBRARY.idFromName(l.id)).space(l.id, user, l.deleted_at !== null);
  return { id: l.id, name: l.name, deleted: l.deleted_at ?? null, ...f };
}

export async function space(env: Env, user: string): Promise<Space> {
  const rows = (await env.DB.prepare("SELECT id, name, deleted_at FROM libraries WHERE user_id = ? AND (deleted_at IS NULL OR deleted_at > ?) ORDER BY created_at")
    .bind(user, now() - UNDELETE_DAYS * DAY).all<{ id: string; name: string; deleted_at: number | null }>()).results;
  const all: LibrarySpace[] = [];
  for (const l of rows) all.push(await librarySpace(env, user, l));
  return { usage: await account(env, user).usage(), libraries: all.filter((l) => l.deleted === null), deleted: all.filter((l) => l.deleted !== null) };
}

/**
 * 云端空间's list of one folder (`GET /v1/libraries/:id/space/files`): its current files, what its history holds by file,
 * or its duplicates; of one type, sorted, a page at a time (versions.files).
 */
export async function spaceFiles(env: Env, user: string, id: string, q: URLSearchParams): Promise<SpaceFiles> {
  const pick = (k: string) => q.get(k);
  return env.LIBRARY.get(env.LIBRARY.idFromName(id)).files(id, user, { view: pick("view"), type: pick("type"), sort: pick("sort"), offset: pick("offset"), limit: pick("limit") });
}

/** At most this many files' history cleared at once by name. */
const CLEAR_PATHS = 1000;

/**
 * 清除历史版本 for a folder (docs/design/cloud-space.md §2): all of it (only its current files stay), the history older
 * than `before`, or by file — `paths`, every file no longer there (`deleted`), `.quiet/`'s own (`internal`). What
 * the rest held is freed within minutes (a collection that removes what was let go of at once).
 */
export async function clearHistory(env: Env, user: string, id: string, b: ClearHistory = {}): Promise<Space> {
  const db = env.DB;
  const audit = (detail: string) => db.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'clear_history', ?, ?)").bind(user, detail, now());
  // Anything not understood is refused rather than read as "all of it".
  if (typeof b !== "object" || b === null || (b.paths !== undefined && !Array.isArray(b.paths)) || (b.deleted !== undefined && typeof b.deleted !== "boolean") || (b.internal !== undefined && typeof b.internal !== "boolean")) fail("bad_request", "paths, deleted, internal or before");
  const byFile = Array.isArray(b.paths) || b.deleted === true || b.internal === true;
  if (byFile && b.before !== undefined) fail("bad_request", "before, or by file: not both");
  if (byFile) {
    const paths = Array.isArray(b.paths) ? b.paths : [];
    if (paths.length > CLEAR_PATHS || !paths.every((p) => typeof p === "string" && p.length > 0 && p.length <= 4096)) fail("bad_request", `paths: up to ${CLEAR_PATHS}`);
    // The index rows that were only older versions go; the collection passes over the versions they named in older commits.
    const forget = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).clearFiles(id, user, { paths, deleted: b.deleted === true, internal: b.internal === true });
    const acct = account(env, user);
    for (let i = 0; i < forget.length; i += 5000) await acct.forget(id, forget.slice(i, i + 5000));
    await audit(`${id} files`).run();
    await acct.scheduleGc(user, 0, true, true);
    return space(env, user);
  }
  if (b.before !== undefined && !(typeof b.before === "number" && Number.isFinite(b.before))) fail("bad_request", "before");
  // The Durable Object also drops the index rows the commits it removed alone had.
  const lib = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).clearHistory(id, user, b.before);
  if (lib.head && lib.removed.length) await audit(b.before === undefined ? id : `${id} before ${b.before}`).run();
  await account(env, user).scheduleGc(user, 0, true, true);
  return space(env, user);
}

/** 永久删除 a folder removed from the cloud: not waiting for its 30 days; its space is freed within minutes. */
export async function purgeLibrary(env: Env, user: string, id: string): Promise<Space> {
  const row = await env.DB.prepare("SELECT 1 FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL").bind(id, user).first();
  if (!row) fail("not_found", "no folder removed from the cloud with that id");
  await account(env, user).dropLibraries(user, [id], true);
  await releasePending(env, user);
  return space(env, user);
}

export async function deleteAccount(env: Env, user: string, confirm: unknown) {
  const u = await env.DB.prepare("SELECT email FROM users WHERE id = ? AND deleted_at IS NULL").bind(user).first<{ email: string }>();
  if (!u) fail("not_found", "no such account");
  if (typeof confirm !== "string" || confirm.trim().toLowerCase() !== u!.email.toLowerCase()) fail("bad_request", "type the account's email to confirm");
  const t = now();
  await env.DB.batch([
    env.DB.prepare("UPDATE users SET deleted_at = ? WHERE id = ?").bind(t, user),
    env.DB.prepare("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL").bind(t, user),
  ]);
  // Sign in with Apple's authorizations revoked at Apple (App Store Review 5.1.1(v)); never holds up the deletion.
  await revoke(env, user);
  await account(env, user).startPurge(user);
}

/** A session's id outside the service: the start of its token's hash, enough to tell a person's sessions apart. */
export const sessionId = (hash: string) => hash.slice(0, 16);

/** The account's sessions that still work, most recently used first; `current`: the asking session's hash. */
export async function sessionsOf(env: Env, user: string, current: string | null): Promise<Session[]> {
  const rows = await env.DB.prepare("SELECT token_hash, kind, device_name, platform, app_version, created_at, last_seen FROM sessions WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ? ORDER BY last_seen DESC LIMIT 200").bind(user, now()).all<any>();
  return rows.results.map((r) => ({ id: sessionId(r.token_hash), kind: r.kind, device_name: r.device_name, platform: r.platform, app_version: r.app_version, created: r.created_at, last_seen: r.last_seen, current: r.token_hash === current }));
}

/**
 * Ends one of the account's sessions (`id`), or all of them (null), and closes their live feeds:
 * that device's next request gets 401 and it asks to sign in again; its folders stay on it.
 */
export async function revokeSessions(env: Env, user: string, id: string | null, current: string | null = null): Promise<Revoked> {
  if (id !== null && !/^[0-9a-f]{16}$/.test(id)) fail("not_found", "no such session");
  const which = id === null ? "" : " AND substr(token_hash, 1, 16) = ?";
  const args = id === null ? [user] : [user, id];
  const rows = (await env.DB.prepare(`SELECT token_hash FROM sessions WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(...args).all<{ token_hash: string }>()).results;
  if (id !== null && !rows.length) fail("not_found", "no such session");
  const t = now();
  await env.DB.batch([
    env.DB.prepare(`UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(t, ...args),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'sessions_revoked', ?, ?)").bind(user, id === null ? `all ${rows.length}` : "one", t),
  ]);
  await closeFeeds(env, user, rows.map((r) => sessionId(r.token_hash)));
  return { revoked: rows.length, current: current !== null && rows.some((r) => r.token_hash === current) };
}

/**
 * Ends the sessions of the device removed from end-to-end encryption (cloud-e2ee.md §6.6 step 1):
 * `device` is its id, and a session's device id may add `-<suffix>` to it (a browser's names its
 * tab) or it to the session's (a device let in again is on the log under a new id). Sessions
 * that never named a device aren't touched.
 */
export async function revokeDevice(env: Env, user: string, device: string, current: string | null = null): Promise<Revoked> {
  if (!/^[A-Za-z0-9-]{8,80}$/.test(device)) fail("bad_request", "device: its id on the device list");
  const which = " AND device_id != '' AND (device_id = ? OR device_id LIKE ? || '-%' OR ? LIKE device_id || '-%')";
  const rows = (await env.DB.prepare(`SELECT token_hash FROM sessions WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(user, device, device, device).all<{ token_hash: string }>()).results;
  if (current !== null && rows.some((r) => r.token_hash === current)) fail("bad_request", "that is this device");
  if (!rows.length) return { revoked: 0, current: false };
  const t = now();
  await env.DB.batch([
    env.DB.prepare(`UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(t, user, device, device, device),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'sessions_revoked', ?, ?)").bind(user, `device ${rows.length}`, t),
  ]);
  await closeFeeds(env, user, rows.map((r) => sessionId(r.token_hash)));
  return { revoked: rows.length, current: false };
}

/** Closes the live feeds those sessions have open, in each of the account's libraries. */
async function closeFeeds(env: Env, user: string, ids: string[]) {
  if (!ids.length) return;
  const libs = (await env.DB.prepare("SELECT id FROM libraries WHERE user_id = ? AND deleted_at IS NULL").bind(user).all<{ id: string }>()).results;
  await Promise.all(libs.map((l) => env.LIBRARY.get(env.LIBRARY.idFromName(l.id)).signedOut(ids).catch(() => {})));
}

function exportBody(r: any, url: string | null = null): Export {
  return { id: r.id, status: r.status, history: !!r.history, created: r.created_at, ready: r.ready_at ?? null, expires: r.expires_at ?? null, bytes: r.bytes, files: r.files, url };
}

export async function startExport(env: Env, user: string, history: boolean, tz: Zone = null): Promise<Export> {
  const t = now();
  const running = await env.DB.prepare("SELECT * FROM exports WHERE user_id = ? AND status = 'running'").bind(user).first<any>();
  if (running) return exportBody(running);
  const n = await env.DB.prepare("SELECT COUNT(*) AS n FROM exports WHERE user_id = ? AND created_at > ?").bind(user, t - DAY).first<{ n: number }>();
  if ((n?.n ?? 0) >= EXPORTS_PER_DAY) fail("rate_limited", `at most ${EXPORTS_PER_DAY} exports a day`, { retry_after: 3600 });
  const id = newId("x_");
  const row = { id, user_id: user, status: "running", history: history ? 1 : 0, r2_key: `exports/${user}/${id}.zip`, bytes: 0, files: 0, created_at: t };
  await env.DB.prepare("INSERT INTO exports (id, user_id, status, history, r2_key, created_at) VALUES (?, ?, 'running', ?, ?, ?)").bind(id, user, row.history, row.r2_key, t).run();
  if (!(await account(env, user).startExport(user, id, history, tz))) {
    await env.DB.prepare("UPDATE exports SET status = 'failed' WHERE id = ?").bind(id).run();
    fail("rate_limited", "an export is already being made", { retry_after: 60 });
  }
  return exportBody(row);
}

export async function exportsOf(env: Env, user: string): Promise<Export[]> {
  const rows = await env.DB.prepare("SELECT * FROM exports WHERE user_id = ? ORDER BY created_at DESC LIMIT 10").bind(user).all<any>();
  return rows.results.map((r) => exportBody(r));
}

/** An export's state; while it's ready, with a fresh one-time link (earlier links stop working). */
export async function exportStatus(env: Env, user: string, id: string): Promise<Export> {
  const r = await env.DB.prepare("SELECT * FROM exports WHERE id = ? AND user_id = ?").bind(id, user).first<any>();
  if (!r) fail("not_found", "no such export");
  if (r.status !== "ready" || r.expires_at < now()) return exportBody(r);
  const token = newId("") + newId("");
  await env.DB.prepare("UPDATE exports SET token_hash = ? WHERE id = ? AND user_id = ?").bind(await sha256hex(token), id, user).run();
  return exportBody(r, `${env.PUBLIC_API.replace(/\/$/, "")}/v1/exports/${id}/${token}`);
}

/**
 * The one-time link: streams the zip. No session: the link is the key, good once. The export
 * itself stays for its 24 hours (Settings › Sync offers it again after a reload; each status read
 * gives a new link), then the hourly Cron removes it. Named by the day it was made where the
 * person is: `day` from the app (its own clock), else the time zone Cloudflare places the
 * request in, else UTC.
 */
export async function downloadExport(env: Env, ctx: ExecutionContext, id: string, token: string, day: string | null = null, zone: string | null = null): Promise<Response> {
  const r = await env.DB.prepare("SELECT * FROM exports WHERE id = ?").bind(id).first<any>();
  const gone = () => fail("not_found", "this download link was used already or has expired; make a new export");
  if (!r || r.status !== "ready" || !r.token_hash || r.expires_at < now() || r.token_hash !== (await sha256hex(token))) return gone();
  const used = await env.DB.prepare("UPDATE exports SET token_hash = NULL WHERE id = ? AND token_hash = ? AND status = 'ready'").bind(id, r.token_hash).run();
  if (used.meta.changes !== 1) return gone();
  const o = await env.OBJECTS.get(r.r2_key);
  if (!o) return gone();
  const { readable, writable } = new FixedLengthStream(o.size);
  ctx.waitUntil(o.body.pipeTo(writable).catch(() => { /* cut short: download it again */ }));
  return new Response(readable, { headers: {
    "Content-Type": "application/zip",
    "Content-Disposition": `attachment; filename="Quiet export ${exportDay(r.created_at, day, zone)}.zip"`,
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff",
  } });
}

/** `YYYY-MM-DD` of `t`: `day` when it is one, else in time zone `zone`, else UTC. */
export function exportDay(t: number, day: string | null, zone: string | null): string {
  if (day && /^\d{4}-\d\d-\d\d$/.test(day)) return day;
  if (zone) try { return new Intl.DateTimeFormat("en-CA", { timeZone: zone, year: "numeric", month: "2-digit", day: "2-digit" }).format(new Date(t)); } catch { /* not a zone */ }
  return new Date(t).toISOString().slice(0, 10);
}

/**
 * End-to-end encryption here (cloud-e2ee.md §11): E2EE as set; unset, off on Quiet's service and
 * `opt-in` on a self-hosted one (cloud-self-host.md §4.4): the person's devices choose, folder by folder.
 */
export function e2eeMode(env: Env): "off" | "opt-in" | "default" {
  if (env.E2EE === "opt-in" || env.E2EE === "default" || env.E2EE === "off") return env.E2EE;
  return env.MODE === "selfhost" ? "opt-in" : "off";
}

export function status(env: Env): Status {
  const e2ee = e2eeMode(env);
  return { ok: true, protocol: P.protocol, min_protocol: 1, min_app: env.MIN_APP ?? null, message: null, e2ee };
}

/**
 * The hourly Cron: finds what is due and hands it to the accounts' Durable
 * Objects, which do the work in their own alarms. Bounded to stay inside one
 * invocation's 50 subrequests; whatever is left is picked up next hour.
 */
export async function due(env: Env) {
  const t = now();
  // Libraries past their 30 days.
  const libs = (await env.DB.prepare("SELECT l.id, l.user_id FROM libraries l JOIN users u ON u.id = l.user_id WHERE l.deleted_at IS NOT NULL AND l.deleted_at < ? AND u.deleted_at IS NULL LIMIT 200")
    .bind(t - UNDELETE_DAYS * DAY).all<{ id: string; user_id: string }>()).results;
  const byUser = new Map<string, string[]>();
  for (const l of libs) byUser.set(l.user_id, [...(byUser.get(l.user_id) ?? []), l.id]);
  for (const [user, ids] of [...byUser].slice(0, 10)) await account(env, user).dropLibraries(user, ids);
  // Accounts being deleted whose purge hasn't finished: nudge them again (idempotent).
  const gone = (await env.DB.prepare("SELECT id FROM users WHERE deleted_at IS NOT NULL AND deleted_at < ? LIMIT 5").bind(t - 600_000).all<{ id: string }>()).results;
  for (const u of gone) await account(env, u.id).startPurge(u.id);
  // Exports past their 24 hours, and ones stuck for two days.
  const old = (await env.DB.prepare("SELECT id, r2_key FROM exports WHERE status IN ('ready', 'downloaded') AND expires_at IS NOT NULL AND expires_at < ? LIMIT 500").bind(t).all<{ id: string; r2_key: string }>()).results;
  if (old.length) await env.OBJECTS.delete(old.map((e) => e.r2_key));
  const stmts = [];
  for (let i = 0; i < old.length; i += 90) {
    const ids = old.slice(i, i + 90).map((e) => e.id);
    stmts.push(env.DB.prepare(`UPDATE exports SET status = CASE status WHEN 'ready' THEN 'expired' ELSE status END, expires_at = NULL, token_hash = NULL WHERE id IN (${ids.map(() => "?").join(",")})`).bind(...ids));
  }
  stmts.push(env.DB.prepare("UPDATE exports SET status = 'failed' WHERE status = 'running' AND created_at < ?").bind(t - 2 * DAY));
  stmts.push(env.DB.prepare("DELETE FROM exports WHERE status != 'running' AND created_at < ? AND expires_at IS NULL").bind(t - 30 * DAY));
  await env.DB.batch(stmts);
  // Accounts whose daily collection hasn't run for two days (their alarm schedules it; this is the safety net).
  const late = (await env.DB.prepare("SELECT id FROM users WHERE deleted_at IS NULL AND created_at < ? AND (gc_at IS NULL OR gc_at < ?) ORDER BY gc_at LIMIT 15").bind(t - 2 * DAY, t - 2 * DAY).all<{ id: string }>()).results;
  for (const u of late) await account(env, u.id).scheduleGc(u.id);
}

type Result<T> = { ok: true; value: T } | { ok: false; code: string; message: string; retry_after?: number };

async function wrap<T>(f: () => Promise<T>): Promise<Result<T>> {
  try { return { ok: true, value: await f() }; }
  catch (e) {
    if (e instanceof ApiError) return { ok: false, code: e.code, message: e.message, ...(e.extra.retry_after ? { retry_after: e.extra.retry_after } : {}) };
    console.error(e);
    return { ok: false, code: "internal", message: "something went wrong on our side" };
  }
}

/**
 * What the web Worker may call (index.ts exports it as the `Internal`
 * entrypoint of a service binding). It is trusted with a user id; it got it
 * from its own session cookie. Failures come back as values, codes intact.
 */
export function internalApi(env: Env) {
  return {
    /** `ip`: the browser's address (the web Worker's request's CF-Connecting-IP), counted against `auth_per_ip_per_minute`. */
    signIn: (idToken: string, nonce: string | null, deviceName: string, ip: string | null = null): Promise<Result<SignedIn>> =>
      wrap(async () => { await limitSignIn(env, ip); return signInWith(env, { id_token: idToken, device_id: "", device_name: deviceName, platform: "web" }, "web", nonce ?? undefined, ip); }),
    /** Apple's form post, read by the web Worker: the token, its code and the nonce it sent (in the clear). */
    signInApple: (identityToken: string, code: string | null, nonce: string, name: string, deviceName: string, ip: string | null = null): Promise<Result<SignedIn>> =>
      wrap(async () => {
        await limitSignIn(env, ip);
        const b: AppleSignIn = { identity_token: identityToken, authorization_code: code ?? undefined, nonce, name, device_id: "", device_name: deviceName, platform: "web" };
        return signInAppleWith(env, b, "web", ip);
      }),
    /** The web's sign-in page asking for a code (`ip`: the browser's). */
    emailStart: (address: string, ip: string | null = null): Promise<Result<EmailSent>> =>
      wrap(async () => { await limitSignIn(env, ip); return email.start(env, email.normalize(address), ip); }),
    /** The code typed there, for a 'web' session. */
    signInEmail: (address: string, code: string, deviceName: string, ip: string | null = null): Promise<Result<SignedIn>> =>
      wrap(async () => { await limitSignIn(env, ip); return signInEmailWith(env, { email: address, code, device_id: "", device_name: deviceName, platform: "web" }, "web", ip); }),
    /** Another way to sign in, added on the web's account page (`nonce`: the one sent Google). */
    link: (user: string, b: LinkSignIn, nonce: string | null): Promise<Result<SignInMethod[]>> => wrap(() => link(env, user, b, nonce ?? undefined)),
    unlink: (user: string, provider: string): Promise<Result<SignInMethod[]>> => wrap(() => unlink(env, user, provider)),
    me: (user: string) => wrap(() => me(env, user)),
    libraries: (user: string) => wrap(async () => ({ libraries: await libraries(env, user), deleted: await deletedLibraries(env, user) })),
    deleteLibrary: (user: string, id: string) => wrap(() => deleteLibrary(env, user, id)),
    undeleteLibrary: (user: string, id: string) => wrap(() => undeleteLibrary(env, user, id)),
    /** `current`: the web session's token hash, to mark it in the list. */
    sessions: (user: string, current: string | null) => wrap(() => sessionsOf(env, user, current)),
    /** `id` null: every session of the account, the web one asking too. */
    revokeSessions: (user: string, id: string | null, current: string | null) => wrap(() => revokeSessions(env, user, id, current)),
    deleteAccount: (user: string, confirm: string) => wrap(() => deleteAccount(env, user, confirm)),
    startExport: (user: string, history: boolean, tz: Zone = null) => wrap(() => startExport(env, user, history, tz)),
    exports: (user: string) => wrap(() => exportsOf(env, user)),
    exportStatus: (user: string, id: string) => wrap(() => exportStatus(env, user, id)),
    status: () => wrap(async () => status(env)),
  };
}
export type InternalApi = ReturnType<typeof internalApi>;
