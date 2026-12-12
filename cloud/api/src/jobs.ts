// The account's long work (docs/design/cloud-sync.md §5.2–5.5), run by the
// Account Durable Object's alarm one step at a time. The service runs on the
// free Workers plan, so no Queues, and each step stays small: a few dozen
// calls to R2, D1 or other objects (50 subrequests per invocation), a few
// MB of data and a few thousand rows. A step returns its next state; the
// alarm saves it and runs the next step right away, or at `due`.
//
// - gc: daily. Thins each library's log (Library.thin), marks every object
//   reachable from what is left (heads first, so usage splits into current
//   and history), then removes what wasn't reached and is older than GRACE.
// - export: plans the files (a library's head tree, plus every version when
//   history is asked for), then writes the zip to R2 as a multipart upload in
//   equal 5 MiB parts; what doesn't fill a part waits in `ex_carry`.
// - drop: a library deleted more than 30 days ago: its Durable Object, its
//   history index and its row; its objects go with the next collection.
// - purge: the account was deleted: libraries, R2 objects, D1 rows, and last
//   this object's own storage.

import * as zlib from "node:zlib";
import { P } from "../../shared/api";
import { BadObject, decodeChunks, decodeCommit, decodeTree, isSealed, parseEnvelope, stored } from "../../shared/objects";
import type { Account } from "./account";
import type { Env } from "./env";
import { centralHeader, component, dataDescriptor, end, localHeader, versionName, wallClock } from "./zip";

export type JobName = "purge" | "drop" | "export" | "gc";
/** The next state (and when to run it; now if absent), null when the job is done, "gone" when the account is. */
export type Step = { state: any; due?: number } | null | "gone";
type Job = (a: Account, user: string, s: any) => Promise<Step>;

const DAY = 86_400_000;
const GRACE = 7 * DAY;
/** Released objects ([`Account.scheduleGc`]) younger than this still wait: they may be on their way into a commit. */
const RELEASE_GRACE = 10 * 60_000;
/** Every part of a multipart upload but the last must be the same size in R2. */
export const PART = 5 * 1024 * 1024;

export const blobKey = (user: string, sha: string) => `u/${user}/o/${sha}`;

export function jobTables(sql: SqlStorage) {
  sql.exec(`
    CREATE TABLE IF NOT EXISTS gc_todo (sha TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS gc_roots (sha TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS gc_hist (sha TEXT NOT NULL, lib TEXT NOT NULL, path TEXT NOT NULL, old INTEGER NOT NULL, PRIMARY KEY (sha, lib, path, old));
    CREATE TABLE IF NOT EXISTS gc_seen (sha TEXT NOT NULL, lib TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (sha, lib, path));
    CREATE TABLE IF NOT EXISTS gc_live (lib TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (lib, path));
    CREATE TABLE IF NOT EXISTS gc_expired (lib TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (lib, path));
    CREATE TABLE IF NOT EXISTS gc_libs (lib TEXT PRIMARY KEY, seq INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS gc_forget (lib TEXT NOT NULL, path TEXT NOT NULL, sha TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (lib, path, sha));
    CREATE TABLE IF NOT EXISTS ex_todo (id INTEGER PRIMARY KEY, a TEXT, b TEXT NOT NULL, prefix TEXT NOT NULL, hist INTEGER NOT NULL, time INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS ex_files (n INTEGER PRIMARY KEY, path TEXT NOT NULL, sha TEXT NOT NULL, size INTEGER NOT NULL, chunks TEXT,
      time INTEGER NOT NULL, crc INTEGER NOT NULL DEFAULT 0, off INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS ex_carry (i INTEGER PRIMARY KEY, bytes BLOB NOT NULL);`);
}

const inList = (n: number) => Array(n).fill("?").join(",");

/** A folder of the account being encrypted (cloud-e2ee.md §8): a key made in the last week, still plaintext. Its encrypted copy goes up as 未完成的上传. */
export async function migrating(env: Env, user: string): Promise<boolean> {
  return !!(await env.DB.prepare(`SELECT 1 FROM libraries l WHERE l.user_id = ? AND l.deleted_at IS NULL AND l.enc = 'none'
      AND EXISTS (SELECT 1 FROM library_keys k WHERE k.library_id = l.id AND k.created_at > ?)`).bind(user, Date.now() - 7 * DAY).first());
}

// ---- Garbage collection and thinning (§5.2, §5.4) ----

async function gc(a: Account, user: string, s: any): Promise<Step> {
  const env = a.x, t = Date.now();
  switch (s.phase) {
    case "start": {
      // Asked for, or one before found what it let go of too young to take: due again now.
      const release = !!a.get("release") || (a.get("release_due") ?? Infinity) <= t;
      // Full, with 未完成的上传 in it and no folder being encrypted (its copy is such an upload): nothing can go up and
      // nothing will use them (an encryption the space cut short, a first upload's batch) — they go now, not in a week.
      const stuck = !release && a.used() + Math.max(1 << 20, a.quota() / 100) >= a.quota()
        && a.sql.exec("SELECT 1 FROM objects WHERE epoch IS NULL AND created < ? LIMIT 1", t - RELEASE_GRACE).toArray().length > 0
        && !(await migrating(env, user));
      // 未完成的上传 let go of too (scheduleGc's `pending`).
      const pending = stuck || (release && !!a.get("release_pending"));
      // Nothing written since the last full run: only thinning and aging need a pass, weekly.
      if (!release && !stuck && !a.get("dirty") && t - (a.get("gc_full") ?? 0) < GRACE) return finishGc(a, user, null);
      a.sql.exec(CLEAR_GC);
      // Deleted libraries too: they can be brought back for 30 days.
      const libs = (await env.DB.prepare("SELECT id FROM libraries WHERE user_id = ? ORDER BY id").bind(user).all<{ id: string }>()).results.map((r) => r.id);
      a.set("dirty", 0);
      a.set("release", 0);
      a.set("release_due", null);
      a.set("release_pending", 0);
      return { state: { phase: "thin", epoch: (a.get("gc_epoch") ?? 0) + 1, started: t, libs, i: 0, release: release || stuck, pending } };
    }
    case "thin": {
      const part: string[] = s.libs.slice(s.i, s.i + 6);
      for (const id of part) {
        // Thinning drops the history index's rows of the commits it removes too (versions.ts).
        const r = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).thin(id, user, s.started, s.started - KEEP_DELETED);
        if (r.head) a.sql.exec("INSERT OR IGNORE INTO gc_todo (sha) VALUES (?)", r.head);
        // The recent commits first, noting every path they have; then the older ones, which keep a
        // file only at a path some recent one has: one deleted before that is left out (KEEP_DELETED).
        const recent = new Set(r.recent);
        for (const c of r.retained) a.sql.exec("INSERT OR IGNORE INTO gc_hist (sha, lib, path, old) VALUES (?, ?, '', ?)", c, id, recent.has(c) ? 0 : 1);
        a.sql.exec("INSERT OR REPLACE INTO gc_libs (lib, seq) VALUES (?, ?)", id, r.seq);
      }
      const i = s.i + part.length;
      return { state: i >= s.libs.length ? { ...s, i, phase: "mark", cur: 1 } : { ...s, i } };
    }
    case "mark": {
      let budget = 1200, empty = false;
      while (budget > 0 && !empty) {
        const rows = a.sql.exec("SELECT sha FROM gc_todo LIMIT 100").toArray();
        if (!rows.length) empty = true;
        for (const r of rows) { a.sql.exec("DELETE FROM gc_todo WHERE sha = ?", r.sha); budget -= mark(a, r.sha as string, s.epoch, s.cur); }
      }
      if (!empty) return { state: s };
      if (s.cur === 1) {
        // The heads are done: now the history only older commits reach (one begun before gc_hist: no library).
        a.sql.exec("INSERT OR IGNORE INTO gc_hist (sha, lib, path, old) SELECT sha, '', '', 0 FROM gc_roots; DELETE FROM gc_roots;");
        return { state: { ...s, cur: 0 } };
      }
      // History walks by path: the recent commits before the older ones.
      let hist = 1200;
      while (hist > 0) {
        const rows = a.sql.exec("SELECT sha, lib, path, old FROM gc_hist ORDER BY old LIMIT 100").toArray();
        if (!rows.length) break;
        for (const r of rows) {
          a.sql.exec("DELETE FROM gc_hist WHERE sha = ? AND lib = ? AND path = ? AND old = ?", r.sha, r.lib, r.path, r.old);
          hist -= markOld(a, r.sha as string, r.lib as string, r.path as string, s.epoch, r.old === 1);
        }
      }
      if (hist <= 0) return { state: s };
      // History: what older versions alone reach, and what nothing reaches (uploaded and never committed,
      // or let go of) until it is swept; not current files. Written since the run began: current.
      a.set("history", a.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects WHERE created < ? AND NOT (epoch IS ? AND cur IS 1)", s.started, s.epoch).one().n);
      // Of it, what no commit reaches at all (an encryption's copy on its way up, an upload cut short): shown apart, not as older versions.
      a.set("pending", a.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects WHERE created < ? AND (epoch IS NULL OR epoch != ?)", s.started, s.epoch).one().n);
      return { state: { ...s, phase: "sweep" } };
    }
    case "sweep": {
      const cutoff = s.started - GRACE;
      // Released: an object reached by an earlier run (it was in a commit) and not by this one goes
      // now, unless written or reused in the last minutes (it may be on its way into a commit). A
      // commit naming one removed meanwhile is refused as missing objects, and the device sends it.
      // `pending`: one no run ever reached (never in a commit) goes as well, once as old.
      const released = s.release ? s.started - RELEASE_GRACE : cutoff, pending = s.pending ? 1 : 0;
      for (let k = 0; k < 5; k++) {
        // Nothing else runs on this object meanwhile, so an upload can't revive an object being removed.
        const n = await a.exclusive(async () => {
          const rows = a.sql.exec("SELECT sha, kind, size, created, bytes IS NULL AS r2 FROM objects WHERE (epoch IS NULL OR epoch != ?) AND (created < ? OR ((epoch IS NOT NULL OR ?) AND created < ?)) LIMIT 1000", s.epoch, cutoff, pending, released).toArray();
          // A small blob kept in the account has nothing in R2.
          const keys = rows.filter((r) => r.kind === "blob" && r.r2).map((r) => blobKey(user, r.sha as string));
          if (keys.length) { try { await env.OBJECTS.delete(keys); } catch (e) { console.error(e); return -1; } }
          for (let i = 0; i < rows.length; i += 90) {
            const part = rows.slice(i, i + 90).map((r) => r.sha as string);
            a.sql.exec(`DELETE FROM objects WHERE sha IN (${inList(part.length)})`, ...part);
          }
          // Booked as history when marking ended (written before the run): no longer there.
          const freed = rows.reduce((n, r) => n + ((r.created as number) < s.started ? (r.size as number) : 0), 0);
          if (freed) { a.set("history", Math.max(0, (a.get("history") ?? 0) - freed)); a.set("pending", Math.max(0, (a.get("pending") ?? 0) - freed)); }
          return rows.length;
        });
        if (n < 0) throw new Error("couldn't delete from R2");
        if (n < 1000) {
          // Let go of but too young to take this time: once more when it isn't.
          if (s.release && a.sql.exec("SELECT COUNT(*) AS n FROM objects WHERE (epoch IS NOT NULL AND epoch != ? AND created >= ?) OR (? AND epoch IS NULL AND created >= ? AND created < ?)", s.epoch, released, pending, released, s.started).one().n) {
            a.set("release_due", s.started + RELEASE_GRACE + 60_000);
            if (pending) a.set("release_pending", 1);
          }
          await forgetExpired(a, user);
          return finishGc(a, user, s);
        }
      }
      return { state: s };
    }
  }
  return finishGc(a, user, null);
}

const CLEAR_GC = "DELETE FROM gc_todo; DELETE FROM gc_roots; DELETE FROM gc_hist; DELETE FROM gc_seen; DELETE FROM gc_live; DELETE FROM gc_expired; DELETE FROM gc_libs;";

/** How long a deleted file stays in older versions: the 30 days its history promises, then its space is free. */
export const KEEP_DELETED = 30 * DAY;

/**
 * Marks one object reached from history, at `path` in library `lib`, and queues what it points at
 * with their paths; returns the work it took. A recent commit's files (`old` false) are noted in
 * gc_live; an older one's file at a path none of them has was deleted more than KEEP_DELETED ago
 * and isn't marked there (gc_expired): kept only if something else still reaches it.
 */
function markOld(a: Account, sha: string, lib: string, path: string, epoch: number, old: boolean): number {
  const r = a.sql.exec("SELECT kind, bytes, epoch, cur FROM objects WHERE sha = ? AND state = 1", sha).toArray()[0];
  if (!r) return 1;
  if (r.kind === "tree") {
    // From a head and nothing to note: all it points at is marked already.
    if (old && r.epoch === epoch && r.cur === 1) return 1;
    if (a.sql.exec("SELECT 1 FROM gc_seen WHERE sha = ? AND lib = ? AND path = ?", sha, lib, path).toArray().length) return 1;
    a.sql.exec("INSERT INTO gc_seen (sha, lib, path) VALUES (?, ?, ?)", sha, lib, path);
  } else if (r.epoch === epoch) return 1;
  const leaf = (s: string) => a.sql.exec("UPDATE objects SET epoch = ?, cur = 0 WHERE sha = ? AND (epoch IS NULL OR epoch != ?)", epoch, s, epoch);
  const push = (s: string, p: string) => a.sql.exec("INSERT OR IGNORE INTO gc_hist (sha, lib, path, old) VALUES (?, ?, ?, ?)", s, lib, p, old ? 1 : 0);
  leaf(sha);
  const b = r.bytes ? new Uint8Array(r.bytes as ArrayBuffer) : null;
  try {
    // An encrypted object: what it names is in its refs; no paths, so its history ends only with
    // the commits that reach it (cloud-e2ee.md §7).
    if (b && isSealed(b)) { const refs = parseEnvelope(b).refs; for (const x of refs) push(x, ""); return 1 + refs.length; }
    if (r.kind === "commit" && b) { push(decodeCommit(b).tree, ""); return 2; }
    if (r.kind === "tree" && b) {
      const items = decodeTree(b);
      for (const it of items) {
        const p = path ? `${path}/${it.name}` : it.name;
        if (it.kind !== "dir" && lib) {
          if (!old) a.sql.exec("INSERT OR IGNORE INTO gc_live (lib, path) VALUES (?, ?)", lib, p);
          else if (!a.sql.exec("SELECT 1 FROM gc_live WHERE lib = ? AND path = ?", lib, p).toArray().length) {
            a.sql.exec("INSERT OR IGNORE INTO gc_expired (lib, path) VALUES (?, ?)", lib, p);
            continue;
          }
        }
        // A version whose history was cleared by file (ops.clearHistory): kept only if something else reaches it.
        if (it.kind !== "dir" && lib && a.sql.exec("SELECT 1 FROM gc_forget WHERE lib = ? AND path = ? AND sha = ?", lib, p, it.sha).toArray().length) continue;
        const [s, k] = stored(it);
        if (k === "blob") leaf(s); else push(s, p);
        if (it.chunks) leaf(it.sha);
      }
      return 1 + items.length;
    }
    if (r.kind === "chunks" && b) { const c = decodeChunks(b); for (const x of c.chunks) leaf(x); return 1 + c.chunks.length; }
  } catch (e) { if (!(e instanceof BadObject)) throw e; }
  return 1;
}

/** The index forgets the files whose space this run let go of: their history is over. */
async function forgetExpired(a: Account, user: string) {
  // Up to the head the run began from: a file made again at the path since keeps its new history.
  const rows = a.sql.exec("SELECT e.lib, e.path, l.seq FROM gc_expired e JOIN gc_libs l ON l.lib = e.lib ORDER BY e.lib").toArray();
  const by = new Map<string, { path: string; seq: number }[]>();
  for (const r of rows) { const l = r.lib as string; if (!by.has(l)) by.set(l, []); by.get(l)!.push({ path: r.path as string, seq: r.seq as number }); }
  for (const [lib, paths] of by) for (let i = 0; i < paths.length; i += 2000) await a.x.LIBRARY.get(a.x.LIBRARY.idFromName(lib)).expire(lib, user, paths.slice(i, i + 2000));
}

/** Marks one object and queues what it points at; returns the work it took. */
function mark(a: Account, sha: string, epoch: number, cur: number): number {
  const r = a.sql.exec("SELECT kind, bytes, epoch FROM objects WHERE sha = ? AND state = 1", sha).toArray()[0];
  if (!r || r.epoch === epoch) return 1;
  a.sql.exec("UPDATE objects SET epoch = ?, cur = ? WHERE sha = ?", epoch, cur, sha);
  const leaf = (s: string) => a.sql.exec("UPDATE objects SET epoch = ?, cur = ? WHERE sha = ? AND (epoch IS NULL OR epoch != ?)", epoch, cur, s, epoch);
  const push = (s: string) => a.sql.exec("INSERT OR IGNORE INTO gc_todo (sha) VALUES (?)", s);
  const b = r.bytes ? new Uint8Array(r.bytes as ArrayBuffer) : null;
  try {
    if (b && isSealed(b)) { const refs = parseEnvelope(b).refs; for (const x of refs) push(x); return 1 + refs.length; }
    if (r.kind === "commit" && b) { push(decodeCommit(b).tree); return 2; }
    if (r.kind === "tree" && b) {
      const items = decodeTree(b);
      for (const it of items) {
        const [s, k] = stored(it);
        if (k === "blob") leaf(s); else push(s);
        if (it.chunks) leaf(it.sha);
      }
      return 1 + items.length;
    }
    if (r.kind === "chunks" && b) { const c = decodeChunks(b); for (const x of c.chunks) leaf(x); return 1 + c.chunks.length; }
  } catch (e) { if (!(e instanceof BadObject)) throw e; }
  return 1;
}

async function finishGc(a: Account, user: string, s: any): Promise<Step> {
  const t = Date.now();
  if (s) {
    a.set("gc_epoch", s.epoch);
    a.set("gc_full", t);
    a.sql.exec(CLEAR_GC);
    // Versions passed over since a day: swept by now (or still reached elsewhere, and kept).
    a.sql.exec("DELETE FROM gc_forget WHERE at < ?", s.started - DAY);
  }
  await a.x.DB.prepare("UPDATE users SET gc_at = ? WHERE id = ?").bind(t, user).run();
  // Something let go of while this ran: once more, now; or once what was too young to take isn't.
  const later = a.get("release_due") as number | null;
  return { state: { phase: "start" }, due: a.get("release") ? t : later !== null && later > t ? later : t + DAY };
}

// ---- Export (§5.5) ----

class ExportFailed extends Error {}

/** Only a device can read an encrypted library's commits: the export leaves them out (cloud-e2ee.md §9). */
const sealedCommit = (a: Account, sha: string) => { const b = a.small(sha, "commit"); return !!b && isSealed(b); };

/** Bytes waiting for a part to fill up, kept between steps. */
class Carry {
  private parts: Uint8Array[] = [];
  length = 0;
  constructor(private a: Account) {
    for (const r of a.sql.exec("SELECT bytes FROM ex_carry ORDER BY i")) this.add(new Uint8Array(r.bytes as ArrayBuffer));
  }
  add(b: Uint8Array) { if (b.length) { this.parts.push(b); this.length += b.length; } }
  take(n: number): Uint8Array {
    const out = new Uint8Array(n);
    let at = 0;
    while (at < n) {
      const p = this.parts[0], k = Math.min(p.length, n - at);
      out.set(p.subarray(0, k), at);
      at += k;
      if (k === p.length) this.parts.shift(); else this.parts[0] = p.subarray(k);
    }
    this.length -= n;
    return out;
  }
  save() {
    const all = this.take(this.length);
    this.add(all);
    this.a.sql.exec("DELETE FROM ex_carry");
    for (let i = 0; i * 1048576 < all.length; i++) this.a.sql.exec("INSERT INTO ex_carry (i, bytes) VALUES (?, ?)", i, all.slice(i * 1048576, (i + 1) * 1048576).buffer);
  }
}

function commitOf(a: Account, sha: string) {
  const b = a.small(sha, "commit");
  if (!b) throw new ExportFailed(`commit ${sha} isn't stored`);

  return decodeCommit(b);
}

function clearExport(a: Account) { a.sql.exec("DELETE FROM ex_todo; DELETE FROM ex_files; DELETE FROM ex_carry;"); }

async function exportJob(a: Account, user: string, s: any): Promise<Step> {
  try { return await exportStep(a, user, s); }
  catch (e) {
    if (!(e instanceof ExportFailed) || s.phase === "fail") throw e;
    console.error("export failed", e.message);
    return exportStep(a, user, { ...s, phase: "fail" });
  }
}

async function exportStep(a: Account, user: string, s: any): Promise<Step> {
  const env = a.x;
  const todo = (prev: string | null, tree: string, prefix: string, hist: number, time: number) =>
    a.sql.exec("INSERT INTO ex_todo (a, b, prefix, hist, time) VALUES (?, ?, ?, ?, ?)", prev, tree, prefix, hist, time);
  switch (s.phase) {
    case "start": {
      clearExport(a);
      const rows = (await env.DB.prepare("SELECT id, name FROM libraries WHERE user_id = ? AND deleted_at IS NULL ORDER BY created_at, id").bind(user).all<any>()).results;
      // Two libraries may share a name; inside the zip they can't.
      const used = new Set<string>();
      const libs = rows.map((r) => {
        const base = component(r.name);
        let name = base;
        for (let k = 2; used.has(name.toLowerCase()) || used.has(`${name} (history)`.toLowerCase()); k++) name = `${base} (${k})`;
        used.add(name.toLowerCase()); used.add(`${name} (history)`.toLowerCase());
        return { id: r.id as string, name };
      });
      return { state: { ...s, phase: "libs", libs, li: 0 } };
    }
    case "libs": {
      const part: { id: string; name: string }[] = s.libs.slice(s.li, s.li + 10);
      for (const l of part) {
        const lib = env.LIBRARY.get(env.LIBRARY.idFromName(l.id));
        const commits = s.history ? await lib.commits(user) : [];
        const head = s.history ? commits[commits.length - 1]?.commit ?? null : (await lib.head()).commit;
        if (head && sealedCommit(a, head)) continue;
        if (head) { const c = commitOf(a, head); todo(null, c.tree, l.name, 0, c.time); }
        let prev: string | null = null;
        for (const x of commits) {
          if (sealedCommit(a, x.commit)) continue;   // after a library was encrypted
          const c = commitOf(a, x.commit);
          if (c.tree !== prev) todo(prev, c.tree, `${l.name} (history)`, 1, c.time);
          prev = c.tree;
        }
      }
      const li = s.li + part.length;
      return { state: { ...s, li, phase: li >= s.libs.length ? "plan" : "libs" } };
    }
    case "plan": {
      // Each item: the files of tree b that tree a didn't have (a is null for a head: all of them).
      let budget = 800, empty = false;
      while (budget > 0) {
        const r = a.sql.exec("SELECT id, a, b, prefix, hist, time FROM ex_todo ORDER BY id LIMIT 1").toArray()[0];
        if (!r) { empty = true; break; }
        a.sql.exec("DELETE FROM ex_todo WHERE id = ?", r.id);
        let items, old;
        try { old = new Map((r.a ? a.tree(r.a as string) : []).map((i) => [i.name, i])); items = a.tree(r.b as string); }
        catch (e) { throw new ExportFailed(`tree: ${(e as Error).message}`); }
        for (const it of items) {
          const o = old.get(it.name);
          if (o && o.kind === it.kind && o.sha === it.sha && o.chunks === it.chunks) continue;
          const path = `${r.prefix}/${it.name}`;
          if (it.kind === "dir") todo(o?.kind === "dir" ? o.sha : null, it.sha, path, r.hist as number, r.time as number);
          // An older version of a file deleted long ago: its contents were let go of (KEEP_DELETED).
          else if (r.hist && !a.sql.exec("SELECT 1 FROM objects WHERE sha = ? AND state = 1", it.chunks ?? it.sha).toArray().length) continue;
          else a.sql.exec("INSERT INTO ex_files (path, sha, size, chunks, time) VALUES (?, ?, ?, ?, ?)",
            r.hist ? versionName(path, wallClock(r.time as number, s.tz ?? null)) : path, it.sha, it.size ?? 0, it.chunks ?? null, r.time);
        }
        budget -= 1 + items.length;
      }
      if (!empty) return { state: s };
      const up = await env.OBJECTS.createMultipartUpload(s.key, { httpMetadata: { contentType: "application/zip" } });
      const first = (a.sql.exec("SELECT MIN(n) AS n FROM ex_files").one().n as number | null) ?? 0;
      return { state: { ...s, phase: "write", uploadId: up.uploadId, parts: [], pos: 0, n: first, off: -1, crc: 0 } };
    }
    case "write":
    case "cd": {
      const up = env.OBJECTS.resumeMultipartUpload(s.key, s.uploadId);
      const out = new Carry(a), st = { ...s, parts: [...s.parts] };
      const push = (b: Uint8Array) => { out.add(b); st.pos += b.length; };
      const flush = async (last: boolean) => {
        while (out.length >= PART) { const p = await up.uploadPart(st.parts.length + 1, out.take(PART)); st.parts.push({ partNumber: p.partNumber, etag: p.etag }); }
        if (last && (out.length > 0 || st.parts.length === 0)) { const p = await up.uploadPart(st.parts.length + 1, out.take(out.length)); st.parts.push({ partNumber: p.partNumber, etag: p.etag }); }
      };
      if (st.phase === "write") {
        let reads = 0, bytes = 0;
        while (reads < 20 && bytes < PART) {
          const f = a.sql.exec("SELECT n, path, sha, size, chunks, time FROM ex_files WHERE n >= ? ORDER BY n LIMIT 1", st.n).toArray()[0] as any;
          if (!f) { st.phase = "cd"; st.cdStart = st.pos; st.cdN = 0; break; }
          if (st.off < 0) { a.sql.exec("UPDATE ex_files SET off = ? WHERE n = ?", st.pos, f.n); push(localHeader(f.path, wallClock(f.time, st.tz ?? null))); st.off = 0; st.crc = 0; }
          if (st.off < f.size) {
            const data = await readRange(a, user, f, st.off, Math.min(f.size - st.off, PART - bytes));
            reads++;
            st.crc = zlib.crc32(data, st.crc);
            push(data);
            st.off += data.length; bytes += data.length;
          }
          if (st.off >= f.size) {
            push(dataDescriptor(st.crc, f.size));
            a.sql.exec("UPDATE ex_files SET crc = ? WHERE n = ?", st.crc, f.n);
            st.n = f.n + 1; st.off = -1;
          }
          await flush(false);
        }
      }
      if (st.phase === "cd") {
        const rows = a.sql.exec("SELECT n, path, time, crc, size, off FROM ex_files WHERE n >= ? ORDER BY n LIMIT 2000", st.cdN).toArray() as any[];
        for (const r of rows) push(centralHeader(r.path, wallClock(r.time, st.tz ?? null), r.crc, r.size, r.off));
        if (rows.length) st.cdN = rows[rows.length - 1].n + 1;
        if (rows.length < 2000) {
          const count = a.sql.exec("SELECT COUNT(*) AS n FROM ex_files").one().n as number;
          push(end(count, st.cdStart, st.pos - st.cdStart));
          await flush(true);
          await up.complete(st.parts);
          clearExport(a);
          const t = Date.now();
          await env.DB.batch([
            env.DB.prepare("UPDATE exports SET status = 'ready', ready_at = ?, expires_at = ?, bytes = ?, files = ? WHERE id = ? AND user_id = ? AND status = 'running'").bind(t, t + DAY, st.pos, count, st.id, user),
            env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'export', ?, ?)").bind(user, st.history ? "history" : "latest", t),
          ]);
          return null;
        }
        await flush(false);
      }
      out.save();
      return { state: st };
    }
    case "fail": {
      if (s.uploadId) { try { await env.OBJECTS.resumeMultipartUpload(s.key, s.uploadId).abort(); } catch { /* gone already */ } }
      clearExport(a);
      await env.DB.prepare("UPDATE exports SET status = 'failed' WHERE id = ? AND user_id = ? AND status = 'running'").bind(s.id, user).run();
      return null;
    }
  }
  return null;
}

/** Up to `want` bytes of a file from `off`; less at a chunk's end. */
async function readRange(a: Account, user: string, f: { sha: string; size: number; chunks: string | null }, off: number, want: number): Promise<Uint8Array> {
  let key = blobKey(user, f.sha), at = off, len = want;
  // A small file kept in the account.
  const held = f.chunks ? null : a.small(f.sha, "blob");
  if (held) {
    const data = held.subarray(off, off + want);
    if (!data.length) throw new ExportFailed(`${f.sha} is shorter than its tree says`);
    return data;
  }
  if (f.chunks) {
    const b = a.small(f.chunks, "chunks");
    if (!b) throw new ExportFailed(`chunk list ${f.chunks} isn't stored`);
    const c = decodeChunks(b), cs = P.chunk_size, i = Math.floor(off / cs);
    if (i >= c.chunks.length) throw new ExportFailed(`chunk list ${f.chunks} is short`);
    at = off - i * cs;
    len = Math.min(want, (i === c.chunks.length - 1 ? f.size - i * cs : cs) - at);
    key = blobKey(user, c.chunks[i]);
  }
  const o = await a.x.OBJECTS.get(key, { range: { offset: at, length: len } });
  if (!o) throw new ExportFailed(`${key} isn't stored`);
  const data = new Uint8Array(await o.arrayBuffer());
  if (!data.length) throw new ExportFailed(`${key} is shorter than its tree says`);
  return data;
}

// ---- Removing libraries and accounts (§5.5) ----

/** One library, for good: its Durable Object, its history index, its row. False when there's more to do. */
async function dropLibrary(a: Account, user: string, id: string): Promise<boolean> {
  const env = a.x;
  await env.LIBRARY.get(env.LIBRARY.idFromName(id)).purge(user);
  for (let k = 0; k < 4; k++) {
    // The history index's rows from before it moved into the library's Durable Object (versions.ts).
    const r = await env.DB.prepare("DELETE FROM file_versions WHERE rowid IN (SELECT rowid FROM file_versions WHERE library_id = ? LIMIT 5000)").bind(id).run();
    if ((r.meta.changes ?? 0) < 5000) {
      await env.DB.prepare("DELETE FROM libraries WHERE id = ? AND user_id = ?").bind(id, user).run();
      return true;
    }
  }
  return false;
}

async function drop(a: Account, user: string, s: any): Promise<Step> {
  const libs: string[] = [...s.libs];
  // Deleted for good by the person (管理空间's 永久删除): not waiting for the 30 days.
  const now: string[] = s.now ?? [];
  for (let n = 0; libs.length && n < 4; n++) {
    // Still deleted and past the 30 days (not brought back meanwhile).
    const due = await a.x.DB.prepare("SELECT 1 FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL AND deleted_at < ?").bind(libs[0], user, now.includes(libs[0]) ? Date.now() : Date.now() - 30 * DAY).first();
    if (due && !(await dropLibrary(a, user, libs[0]))) return { state: { libs, now } };
    libs.shift();
  }
  if (libs.length) return { state: { libs, now } };
  // Its objects are unreachable now: collect them soon, at once for those deleted for good.
  await a.scheduleGc(user, 0, true, now.length > 0);
  return null;
}

async function purge(a: Account, user: string, s: any): Promise<Step> {
  const env = a.x;
  switch (s.phase) {
    case "start": {
      const ex = a.job("export");
      if (ex?.state.uploadId) { try { await env.OBJECTS.resumeMultipartUpload(ex.state.key, ex.state.uploadId).abort(); } catch { /* gone already */ } }
      for (const n of ["export", "gc", "drop"] as const) a.dropJob(n);
      clearExport(a);
      a.sql.exec("DELETE FROM gc_todo; DELETE FROM gc_roots;");
      return { state: { phase: "libraries" } };
    }
    case "libraries": {
      const libs = (await env.DB.prepare("SELECT id FROM libraries WHERE user_id = ? LIMIT 5").bind(user).all<{ id: string }>()).results;
      if (!libs.length) return { state: { phase: "r2", prefix: 0 } };
      for (const l of libs) await dropLibrary(a, user, l.id);
      return { state: s };
    }
    case "r2": {
      const prefixes = [`u/${user}/`, `exports/${user}/`];
      let p: number = s.prefix;
      for (let calls = 0; calls < 30 && p < prefixes.length; calls += 2) {
        const list = await env.OBJECTS.list({ prefix: prefixes[p], limit: 1000 });
        if (!list.objects.length) { p++; continue; }
        await env.OBJECTS.delete(list.objects.map((o) => o.key));
      }
      return { state: p < prefixes.length ? { ...s, prefix: p } : { phase: "rows" } };
    }
    case "rows": {
      const t = Date.now();
      await env.DB.batch([
        env.DB.prepare("DELETE FROM exports WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM sessions WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM identities WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM apple_tokens WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM audit WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM users WHERE id = ?").bind(user),
        // The only trace left: that this account id was deleted, and when.
        env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'account_deleted', '', ?)").bind(user, t),
      ]);
      return "gone";
    }
  }
  return { state: { phase: "start" } };
}

/** In order of priority: an account being deleted does nothing else. */
export const JOBS: Record<JobName, Job> = { purge, drop, export: exportJob, gc };
