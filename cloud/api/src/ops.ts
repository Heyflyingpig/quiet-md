// Account-level operations, shared by the HTTP routes (index.ts) and the
// web Worker, which reaches them over a service binding (Internal) with the
// user id of its own cookie session. Every query is scoped by that user id.

import { revoke } from "./apple";
import { P, type Amount, type AppleSignIn, type DeletedLibrary, type LibrarySpace, type Space, type SpaceFiles, type SpaceView, type SpaceType, type SpaceSort, type ClearHistory, type Export, type LinkSignIn, type Library as LibraryBody, type Me, type Revoked, type Session, type EmailSent, type SignInMethod, type SignedIn, type Status } from "../../shared/api";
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
  return { id: r.id, name: r.name, format: r.format, head: r.head ?? null, created: r.created_at, updated: r.updated_at, bytes: r.bytes ?? 0, files: r.files ?? 0 };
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

/** A folder's latest version of each path (the history index), `sha` null for one removed. */
const LAST = "WITH last AS (SELECT path, sha, size, MAX(seq) AS seq FROM file_versions WHERE library_id = ?1 GROUP BY path)";
/** What only older versions hold: each kept version (by id) not among the current files. */
const OLD = `${LAST}, cur AS (SELECT sha FROM last WHERE sha IS NOT NULL),
  old AS (SELECT DISTINCT path, sha, size FROM file_versions WHERE library_id = ?1 AND sha IS NOT NULL AND sha NOT IN (SELECT sha FROM cur))`;
/** Pictures and PDFs count as attachments wherever a folder keeps them (an Obsidian vault's `attachments/` as much as `.assets/`), as clients sync them (`shown::ATTACHMENTS`). */
const KIND = `CASE WHEN path LIKE '.quiet/trash/%' THEN 'trash' WHEN path LIKE '.quiet/%' THEN 'other'
  WHEN path LIKE '.assets/%' OR path LIKE '%/.assets/%' OR ${["png", "jpg", "jpeg", "gif", "webp", "bmp", "pdf"].map((e) => `lower(path) LIKE '%.${e}'`).join(" OR ")} THEN 'attachments' ELSE 'documents' END`;
/** The largest files and kept versions a folder lists. */
const LARGEST = 20;
const ext = (es: string[]) => es.map((e) => `lower(path) LIKE '%.${e}'`).join(" OR ");
const IN_ASSETS = "(path LIKE '.assets/%' OR path LIKE '%/.assets/%')";
/** A file as people sort them (docs/design/cloud-space.md): the document kinds Quiet opens (`shown::LIBRARY_FILES`, 数据表 apart), pictures, the rest. */
const TYPE = `CASE WHEN path LIKE '.quiet/trash/%' THEN 'trash' WHEN path LIKE '.quiet/%' THEN 'internal'
  WHEN lower(path) LIKE '%.sqlite' THEN 'tables'
  WHEN ${ext(["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "heic", "avif", "tif", "tiff"])} THEN 'pictures'
  WHEN NOT ${IN_ASSETS} AND (${ext(["xml", "md", "markdown", "mdown", "excalidraw"])}) THEN 'documents' ELSE 'files' END`;
/** A row of the history index that an older version only is (later rows at its path, or a removal). */
const SUPERSEDED = "(f.sha IS NULL OR EXISTS (SELECT 1 FROM file_versions g WHERE g.library_id = f.library_id AND g.path = f.path AND g.seq > f.seq))";
const USER_PATH = "path NOT LIKE '.quiet/%'";
/** `.quiet/`'s own files (索引和设置): metadata, comments, the format; not its 回收站, which holds pages. */
const INTERNAL = "(path LIKE '.quiet/%' AND path NOT LIKE '.quiet/trash/%')";

/**
 * What clearing the history up to seq `b` (the last commit it removes; `r` the first it keeps) would free, about:
 * the versions of rows up to `b` that the first commit kept no longer has (`SUPERSEDED` up to `r`), less those a row kept names.
 */
function ageQuery(db: D1Database, id: string, b: number, r: number) {
  return db.prepare(`WITH gone AS (SELECT f.sha, f.size FROM file_versions f WHERE f.library_id = ?1 AND f.seq <= ?2 AND f.sha IS NOT NULL
      AND EXISTS (SELECT 1 FROM file_versions g WHERE g.library_id = ?1 AND g.path = f.path AND g.seq > f.seq AND g.seq <= ?3)),
    stay AS (SELECT f.sha FROM file_versions f WHERE f.library_id = ?1 AND f.sha IS NOT NULL AND (f.seq > ?2
      OR NOT EXISTS (SELECT 1 FROM file_versions g WHERE g.library_id = ?1 AND g.path = f.path AND g.seq > f.seq AND g.seq <= ?3)))
    SELECT COALESCE(SUM(size), 0) AS bytes FROM (SELECT sha, MAX(size) AS size FROM gone WHERE sha NOT IN (SELECT sha FROM stay) GROUP BY sha)`).bind(id, b, r);
}

async function librarySpace(env: Env, l: { id: string; name: string; deleted_at: number | null }): Promise<LibrarySpace> {
  const db = env.DB, t = now();
  // Where clearing the history older than a week, a month, three months would cut the log (the server's clock, as clearing does).
  const cuts = l.deleted_at === null ? await env.LIBRARY.get(env.LIBRARY.idFromName(l.id)).cuts([t - 7 * DAY, t - 30 * DAY, t - 90 * DAY]) : [];
  const age = (i: number) => cuts[i] && cuts[i].b > 0 ? ageQuery(db, l.id, cuts[i].b, cuts[i].r) : db.prepare("SELECT 0 AS bytes");
  const [kinds, largest, hist, histTotal, types, gone, internal, dups, d7, d30, d90] = await db.batch([
    db.prepare(`${LAST} SELECT ${KIND} AS kind, COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes FROM last WHERE sha IS NOT NULL GROUP BY kind`).bind(l.id),
    db.prepare(`${LAST} SELECT path, size FROM last WHERE sha IS NOT NULL ORDER BY size DESC LIMIT ${LARGEST}`).bind(l.id),
    db.prepare(`${OLD} SELECT old.path AS path, COUNT(*) AS versions, SUM(old.size) AS bytes, COALESCE((SELECT last.sha IS NULL FROM last WHERE last.path = old.path), 1) AS deleted
      FROM old GROUP BY old.path ORDER BY bytes DESC LIMIT ${LARGEST}`).bind(l.id),
    db.prepare(`${OLD} SELECT COALESCE(SUM(size), 0) AS bytes, (SELECT COUNT(DISTINCT path) FROM old) AS files FROM (SELECT sha, MAX(size) AS size FROM old GROUP BY sha)`).bind(l.id),
    db.prepare(`${LAST} SELECT ${TYPE} AS type, COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes FROM last WHERE sha IS NOT NULL GROUP BY type`).bind(l.id),
    db.prepare(`${OLD} SELECT COALESCE(SUM(size), 0) AS bytes, (SELECT COUNT(DISTINCT path) FROM old WHERE path IN (SELECT path FROM last WHERE sha IS NULL)) AS files
      FROM (SELECT sha, MAX(size) AS size FROM old WHERE path IN (SELECT path FROM last WHERE sha IS NULL) GROUP BY sha)`).bind(l.id),
    db.prepare(`${OLD} SELECT COALESCE(SUM(size), 0) AS bytes, (SELECT COUNT(DISTINCT path) FROM old WHERE ${INTERNAL}) AS files FROM (SELECT sha, MAX(size) AS size FROM old WHERE ${INTERNAL} GROUP BY sha)`).bind(l.id),
    db.prepare(`${LAST} SELECT COUNT(*) AS groups, COALESCE(SUM(n), 0) AS files, COALESCE(SUM(size * (n - 1)), 0) AS bytes
      FROM (SELECT sha, COUNT(*) AS n, MAX(size) AS size FROM last WHERE sha IS NOT NULL AND ${USER_PATH} AND size > 0 GROUP BY sha HAVING COUNT(*) > 1)`).bind(l.id),
    age(0), age(1), age(2),
  ]);
  const zero = (): Amount => ({ bytes: 0, files: 0 });
  const k = { documents: zero(), attachments: zero(), trash: zero(), other: zero() };
  for (const r of kinds.results as any[]) k[r.kind as keyof typeof k] = { bytes: r.bytes, files: r.files };
  const ty = { documents: zero(), pictures: zero(), files: zero(), tables: zero(), internal: zero(), trash: zero() };
  for (const r of types.results as any[]) ty[r.type as keyof typeof ty] = { bytes: r.bytes, files: r.files };
  const current = Object.values(k).reduce((a, b) => ({ bytes: a.bytes + b.bytes, files: a.files + b.files }), zero());
  const h = (histTotal.results as any[])[0] ?? { bytes: 0, files: 0 };
  const g = (gone.results as any[])[0] ?? { bytes: 0, files: 0 };
  const d = (dups.results as any[])[0] ?? { groups: 0, files: 0, bytes: 0 };
  const hi = (internal.results as any[])[0] ?? { bytes: 0, files: 0 };
  const freed = (r: D1Result) => ((r.results as any[])[0]?.bytes as number) ?? 0;
  return {
    id: l.id, name: l.name, deleted: l.deleted_at ?? null, current, kinds: k,
    history: { bytes: h.bytes ?? 0, files: h.files ?? 0 },
    largest: (largest.results as any[]).map((r) => ({ path: r.path, size: r.size })),
    largest_history: (hist.results as any[]).map((r) => ({ path: r.path, bytes: r.bytes, versions: r.versions, deleted: !!r.deleted })),
    types: ty, history_deleted: { bytes: g.bytes ?? 0, files: g.files ?? 0 }, history_internal: { bytes: hi.bytes ?? 0, files: hi.files ?? 0 },
    history_age: { d7: freed(d7), d30: freed(d30), d90: freed(d90) },
    duplicates: { groups: d.groups ?? 0, files: d.files ?? 0, bytes: d.bytes ?? 0 },
  };
}

export async function space(env: Env, user: string): Promise<Space> {
  const rows = (await env.DB.prepare("SELECT id, name, deleted_at FROM libraries WHERE user_id = ? AND (deleted_at IS NULL OR deleted_at > ?) ORDER BY created_at")
    .bind(user, now() - UNDELETE_DAYS * DAY).all<{ id: string; name: string; deleted_at: number | null }>()).results;
  const all: LibrarySpace[] = [];
  for (const l of rows) all.push(await librarySpace(env, l));
  return { usage: await account(env, user).usage(), libraries: all.filter((l) => l.deleted === null), deleted: all.filter((l) => l.deleted !== null) };
}

const VIEWS: SpaceView[] = ["files", "history", "duplicates"];
const TYPES: SpaceType[] = ["all", "documents", "pictures", "files", "tables"];
const SORTS: SpaceSort[] = ["size", "name", "time", "versions"];

/**
 * 云端空间's list of one folder (`GET /v1/libraries/:id/space/files`): its current files, what its history holds by file
 * (deleted files too), or its duplicates (current files sharing contents, a group after another, the largest first);
 * of one type, sorted, a page at a time. `.quiet/` is never listed (the page shows it as one row).
 */
export async function spaceFiles(env: Env, id: string, q: URLSearchParams): Promise<SpaceFiles> {
  const pick = <T extends string>(v: string | null, all: T[]): T => (all.includes(v as T) ? (v as T) : all[0]);
  const view = pick(q.get("view"), VIEWS), type = pick(q.get("type"), TYPES), sort = pick(q.get("sort"), SORTS);
  const offset = Math.max(0, Math.floor(Number(q.get("offset")) || 0)), limit = Math.min(200, Math.max(1, Math.floor(Number(q.get("limit")) || 50)));
  const typed = type === "all" ? "" : `AND (${TYPE}) = '${type}'`;
  // Per path: its latest row, how many older versions there are, and what only they hold.
  const base = `${LAST}, cur AS (SELECT sha FROM last WHERE sha IS NOT NULL),
    olds AS (SELECT path, COUNT(DISTINCT sha) AS versions, SUM(size) AS bytes FROM (SELECT DISTINCT path, sha, size FROM file_versions WHERE library_id = ?1 AND sha IS NOT NULL AND sha NOT IN (SELECT sha FROM cur)) GROUP BY path),
    lastgood AS (SELECT f.path, f.size, f.sha FROM file_versions f JOIN (SELECT path, MAX(seq) AS seq FROM file_versions WHERE library_id = ?1 AND sha IS NOT NULL GROUP BY path) m ON m.path = f.path AND m.seq = f.seq WHERE f.library_id = ?1),
    copies AS (SELECT sha, COUNT(*) AS n FROM last WHERE sha IS NOT NULL AND ${USER_PATH} GROUP BY sha),
    rows AS (SELECT last.path AS path, CASE WHEN last.sha IS NULL THEN COALESCE(lastgood.size, 0) ELSE last.size END AS size, COALESCE(last.sha, lastgood.sha) AS sha,
      (SELECT time FROM file_versions WHERE library_id = ?1 AND path = last.path AND seq = last.seq) AS time,
      COALESCE(olds.versions, 0) AS versions, COALESCE(olds.bytes, 0) AS history_bytes, last.sha IS NULL AS deleted, COALESCE(copies.n, 0) AS copies
      FROM last LEFT JOIN olds ON olds.path = last.path LEFT JOIN lastgood ON lastgood.path = last.path LEFT JOIN copies ON copies.sha = last.sha WHERE ${USER_PATH.replace("path", "last.path")})`;
  // A file deleted whose contents live on (renamed, moved) holds nothing of its own: not listed.
  const where = view === "files" ? "NOT deleted" : view === "history" ? "history_bytes > 0" : "NOT deleted AND copies > 1 AND size > 0";
  const order = view === "duplicates"
    ? "size * copies DESC, sha, path"
    : { size: view === "history" ? "history_bytes DESC, path" : "size DESC, path", name: "path COLLATE NOCASE", time: "time DESC, path", versions: "versions DESC, history_bytes DESC, path" }[sort];
  const db = env.DB;
  const [count, items] = await db.batch([
    db.prepare(`${base} SELECT COUNT(*) AS n FROM rows WHERE (${where}) ${typed}`).bind(id),
    db.prepare(`${base} SELECT * FROM rows WHERE (${where}) ${typed} ORDER BY ${order} LIMIT ?2 OFFSET ?3`).bind(id, limit, offset),
  ]);
  return {
    total: ((count.results as any[])[0]?.n as number) ?? 0,
    items: (items.results as any[]).map((r) => ({ path: r.path, size: r.size ?? 0, sha: r.sha ?? null, time: r.time ?? 0, versions: r.versions ?? 0, history_bytes: r.history_bytes ?? 0, deleted: !!r.deleted, copies: r.copies ?? 0, group: view === "duplicates" ? r.sha : null })),
  };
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
    // Which paths, as a condition on `f`: named, no longer there, or `.quiet/`'s own (its 回收站 aside, which holds pages).
    const conds: { sql: string; args: unknown[] }[] = [];
    for (let i = 0; i < paths.length; i += 90) { const part = paths.slice(i, i + 90); conds.push({ sql: `f.path IN (${part.map(() => "?").join(",")})`, args: part }); }
    if (b.deleted) conds.push({ sql: "f.path IN (SELECT path FROM (SELECT path, sha, MAX(seq) FROM file_versions WHERE library_id = ?1 GROUP BY path) WHERE sha IS NULL)", args: [] });
    if (b.internal) conds.push({ sql: INTERNAL.replaceAll("path", "f.path"), args: [] });
    // The versions the collection is to pass over from older commits, then the index rows that were only they.
    const forget: { path: string; sha: string }[] = [];
    for (const c of conds) {
      const rows = await db.prepare(`SELECT DISTINCT f.path, f.sha FROM file_versions f WHERE f.library_id = ?1 AND f.sha IS NOT NULL AND ${SUPERSEDED} AND ${c.sql}`).bind(id, ...c.args).all<{ path: string; sha: string }>();
      forget.push(...rows.results);
    }
    const acct = account(env, user);
    for (let i = 0; i < forget.length; i += 5000) await acct.forget(id, forget.slice(i, i + 5000));
    await db.batch([...conds.map((c) => db.prepare(`DELETE FROM file_versions AS f WHERE f.library_id = ?1 AND ${SUPERSEDED} AND ${c.sql}`).bind(id, ...c.args)), audit(`${id} files`)]);
    await acct.scheduleGc(user, 0, true, true);
    return space(env, user);
  }
  if (b.before !== undefined && !(typeof b.before === "number" && Number.isFinite(b.before))) fail("bad_request", "before");
  const lib = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).clearHistory(user, b.before);
  if (lib.head && lib.removed.length) {
    // The index keeps what the commits left still have: a row up to the last removed one goes when it was replaced
    // by the first commit kept (or removed); the rest of a file's rows stay.
    const last = Math.max(...lib.removed);
    await db.batch([
      db.prepare("DELETE FROM file_versions AS f WHERE f.library_id = ?1 AND f.seq <= ?2 AND (f.sha IS NULL OR EXISTS (SELECT 1 FROM file_versions g WHERE g.library_id = ?1 AND g.path = f.path AND g.seq > f.seq AND g.seq <= ?3))").bind(id, last, lib.kept),
      // A removal with nothing left before it says nothing.
      db.prepare("DELETE FROM file_versions AS f WHERE f.library_id = ?1 AND f.sha IS NULL AND NOT EXISTS (SELECT 1 FROM file_versions g WHERE g.library_id = ?1 AND g.path = f.path AND g.seq < f.seq AND g.sha IS NOT NULL)").bind(id),
      audit(b.before === undefined ? id : `${id} before ${b.before}`),
    ]);
  }
  await account(env, user).scheduleGc(user, 0, true, true);
  return space(env, user);
}

/** 永久删除 a folder removed from the cloud: not waiting for its 30 days; its space is freed within minutes. */
export async function purgeLibrary(env: Env, user: string, id: string): Promise<Space> {
  const row = await env.DB.prepare("SELECT 1 FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL").bind(id, user).first();
  if (!row) fail("not_found", "no folder removed from the cloud with that id");
  await account(env, user).dropLibraries(user, [id], true);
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

export function status(env: Env): Status {
  return { ok: true, protocol: P.protocol, min_protocol: 1, min_app: env.MIN_APP ?? null, message: null };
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
