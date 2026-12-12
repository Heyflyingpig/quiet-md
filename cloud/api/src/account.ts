// One Durable Object per account (docs/design/cloud-sync.md §5.1): the
// account's object index and its small objects. Blobs live in R2; trees,
// commits and chunk lists live here, in the object's SQLite, so checking a
// commit before its head moves and comparing two trees read no network.
// Usage and the space limit are counted here too, in one place.
//
// The account's long work runs here as well, in alarm steps small enough
// for the free Workers plan (jobs.ts): garbage collection and history
// thinning, exports, removing libraries for good and deleting the account.

import { DurableObject } from "cloudflare:workers";
import { P, type ChangedFile } from "../../shared/api";
import { BadObject, OBJECT_VERSION, decodeCommit, decodeTree, diff, encodeCommit, introduced, introducedRefs, isSealed, objectSha, parseEnvelope, type Item, type Kind } from "../../shared/objects";
import { closePair, listPairs, openPair, pairTables, postPair, readPair, type PairError } from "./keys";
import type { PairBox, PairBoxes, PairMessages } from "../../shared/api";
import { withObjects } from "./blobs";
import type { Env } from "./env";
import { quota as selfQuota, selfhost } from "./selfhost";
import { JOBS, jobTables, type JobName, type Step } from "./jobs";
import type { Zone } from "./zip";

export interface Small { sha: string; kind: Kind; bytes: ArrayBuffer }

/** A change between two commits' trees, for the file history index. */
export interface PathChange { path: string; sha: string | null; size: number }

export type Verified =
  | { ok: true; time: number; device_name: string; message: string; parent: string | null; changes: PathChange[]; bytes: number; files: number; sealed?: boolean }
  | { ok: false; code: "missing_objects" | "bad_object" | "upgrade_required"; message: string; missing?: string[] };

/** `/changes` works out at most this many trees and files; past it the device compares the trees itself. */
export const MAX_CHANGE_TREES = 400, MAX_CHANGES = 2000;
/** The trees `/changes` sends along, at most (besides the contents' budget). */
export const MAX_CHANGE_TREE_BYTES = 1024 * 1024;

export const DAY = 86_400_000;
/** Objects younger than this are never collected: they may be on their way into a commit. */
export const GRACE = 7 * DAY;
/** A commit taking this much away has the split between current files and history worked out again soon. */
export const BIG_REMOVAL = 8 * 1024 * 1024;

/**
 * Blobs up to this size (most notes) are kept in the account's SQLite rather than R2: a row
 * written instead of an R2 write, and no R2 read to send them (docs/design/history-and-sync.md §1.3).
 */
export const INLINE_BLOB = 64 * 1024;

export class Account extends DurableObject<Env> {
  sql: SqlStorage;
  /** Set once the account's storage was wiped (deletion): nothing more happens here. */
  gone = false;
  private running = false;
  private gcKnown = false;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    withObjects(env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS objects (
        sha TEXT PRIMARY KEY, kind TEXT NOT NULL, size INTEGER NOT NULL,
        state INTEGER NOT NULL,          -- 0 being uploaded, 1 stored
        bytes BLOB,                      -- trees, commits, chunk lists, and blobs up to INLINE_BLOB (the rest are in R2)
        created INTEGER NOT NULL);       -- written, or last confirmed present to a client
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v);
      CREATE TABLE IF NOT EXISTS jobs (name TEXT PRIMARY KEY, due INTEGER NOT NULL, state TEXT NOT NULL);`);
    const cols = new Set(this.sql.exec("PRAGMA table_info(objects)").toArray().map((r) => r.name as string));
    // epoch: the last garbage collection that reached it; cur: reached from a head (1) or only from history (0).
    if (!cols.has("epoch")) this.sql.exec("ALTER TABLE objects ADD COLUMN epoch INTEGER; ALTER TABLE objects ADD COLUMN cur INTEGER;");
    this.sql.exec("CREATE INDEX IF NOT EXISTS objects_created ON objects(created)");
    jobTables(this.sql);
    pairTables(this.sql);
  }

  /** The bindings, for the jobs. */
  get x(): Env { return this.env; }
  /** Runs `f` with no other call on this object interleaving. */
  exclusive<T>(f: () => Promise<T>): Promise<T> { return this.ctx.blockConcurrencyWhile(f); }

  get(k: string): any { return this.sql.exec("SELECT v FROM meta WHERE k = ?", k).toArray()[0]?.v ?? null; }
  set(k: string, v: unknown) { this.sql.exec("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)", k, v); }

  quota(): number { return this.get("quota") ?? (selfhost(this.env) ? selfQuota(this.env) : P.quota_bytes); }
  setQuota(bytes: number) { this.set("quota", bytes); }

  used(): number { return this.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects").one().n as number; }

  /** `history`: bytes only older versions reach, as of the last garbage collection; the rest is `current`. */
  usage() {
    const used = this.used(), history = Math.min(used, this.get("history") ?? 0);
    return { current: used - history, history, quota: this.quota(), pending: Math.min(history, this.get("pending") ?? 0) };
  }

  /**
   * Objects a client was just told are stored, or reused: their grace starts
   * again, so a collection running meanwhile can't remove what a commit is
   * about to point at.
   */
  private touch(shas: string[]) {
    const t = Date.now();
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      this.sql.exec(`UPDATE objects SET created = ? WHERE created < ? AND sha IN (${part.map(() => "?").join(",")})`, t, t - DAY, ...part);
    }
  }

  /** Which of `shas` aren't stored. */
  missing(shas: string[]): string[] {
    const have = new Set<string>();
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha FROM objects WHERE state = 1 AND sha IN (${part.map(() => "?").join(",")})`, ...part)) have.add(r.sha as string);
    }
    this.touch([...have]);
    return shas.filter((s) => !have.has(s));
  }

  /** Room for a blob about to go to R2; false when the space is full. Stored already: true. `extra`: room past the quota
   * while a folder is being encrypted (`migratingRoom` in index.ts). */
  reserve(sha: string, size: number, extra = 0): boolean {
    const row = this.sql.exec("SELECT state FROM objects WHERE sha = ?", sha).toArray()[0];
    if (row) { this.touch([sha]); return true; }
    if (this.used() + size > this.quota() + extra) return false;
    this.sql.exec("INSERT INTO objects (sha, kind, size, state, created) VALUES (?, 'blob', ?, 0, ?)", sha, size, Date.now());
    return true;
  }

  stored(sha: string) { this.sql.exec("UPDATE objects SET state = 1 WHERE sha = ?", sha); }
  release(sha: string) { this.sql.exec("DELETE FROM objects WHERE sha = ? AND state = 0", sha); }

  /** A tree, commit or chunk list, already checked against its id. False when the space is full. */
  putSmall(sha: string, kind: Kind, bytes: ArrayBuffer, extra = 0): boolean {
    if (this.sql.exec("SELECT 1 FROM objects WHERE sha = ? AND state = 1", sha).toArray().length) { this.touch([sha]); return true; }
    if (this.used() + bytes.byteLength > this.quota() + extra) return false;
    this.sql.exec("INSERT OR REPLACE INTO objects (sha, kind, size, state, bytes, created) VALUES (?, ?, ?, 1, ?, ?)", sha, kind, bytes.byteLength, bytes, Date.now());
    return true;
  }

  /**
   * Many objects at once (`/objects/upload`), all or none against the space:
   * small ones are stored here, blobs are reserved. Returns the blobs the
   * caller must now put in R2 and confirm with `storedMany`.
   */
  accept(objs: { sha: string; kind: Kind; size: number; bytes?: ArrayBuffer }[], extra = 0): { ok: boolean; put: string[] } {
    // A small blob comes with its bytes (`inlined`): kept here, not in R2.
    const have = new Map<string, number>();
    for (let i = 0; i < objs.length; i += 90) {
      const part = objs.slice(i, i + 90).map((o) => o.sha);
      for (const r of this.sql.exec(`SELECT sha, state FROM objects WHERE sha IN (${part.map(() => "?").join(",")})`, ...part)) have.set(r.sha as string, r.state as number);
    }
    const fresh = objs.filter((o) => !have.has(o.sha));
    const adding = fresh.reduce((n, o) => n + o.size, 0);
    if (adding && this.used() + adding > this.quota() + extra) return { ok: false, put: [] };
    const t = Date.now();
    for (const o of fresh) {
      if (o.kind === "blob" && !o.bytes) this.sql.exec("INSERT INTO objects (sha, kind, size, state, created) VALUES (?, 'blob', ?, 0, ?)", o.sha, o.size, t);
      else this.sql.exec("INSERT INTO objects (sha, kind, size, state, bytes, created) VALUES (?, ?, ?, 1, ?, ?)", o.sha, o.kind, o.size, o.bytes!, t);
    }
    // A small blob reserved before but never confirmed (an upload cut short) is kept here now.
    for (const o of objs) if (o.kind === "blob" && o.bytes && have.get(o.sha) === 0) this.sql.exec("UPDATE objects SET state = 1, bytes = ? WHERE sha = ?", o.bytes, o.sha);
    this.touch([...have.keys()]);
    // Blobs for R2 reserved before but never confirmed are put again.
    return { ok: true, put: objs.filter((o) => o.kind === "blob" && !o.bytes && have.get(o.sha) !== 1).map((o) => o.sha) };
  }

  storedMany(shas: string[]) { for (const s of shas) this.stored(s); }

  /** Small objects by id (those it has). */
  getSmall(shas: string[]): Small[] {
    const out: Small[] = [];
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha, kind, bytes FROM objects WHERE state = 1 AND bytes IS NOT NULL AND sha IN (${part.map(() => "?").join(",")})`, ...part))
        out.push({ sha: r.sha as string, kind: r.kind as Kind, bytes: r.bytes as ArrayBuffer });
    }
    return out;
  }

  /** How each id is stored: `small`, `blob`, or absent. */
  kinds(shas: string[]): Record<string, Kind> {
    const out: Record<string, Kind> = {};
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha, kind FROM objects WHERE state = 1 AND sha IN (${part.map(() => "?").join(",")})`, ...part)) out[r.sha as string] = r.kind as Kind;
    }
    return out;
  }

  small(sha: string, kind: Kind): Uint8Array | null {
    const r = this.sql.exec("SELECT bytes FROM objects WHERE sha = ? AND kind = ? AND state = 1 AND bytes IS NOT NULL", sha, kind).toArray()[0];
    return r ? new Uint8Array(r.bytes as ArrayBuffer) : null;
  }

  /**
   * The ids a stored object of an encrypted library names (its envelope's refs): `[]` for a leaf
   * (a blob, here or in R2), null when it isn't stored (cloud-e2ee.md §7).
   */
  refsOf(sha: string): string[] | null {
    const r = this.sql.exec("SELECT bytes FROM objects WHERE sha = ? AND state = 1", sha).toArray()[0];
    if (!r) return null;
    if (!r.bytes) return [];
    const b = new Uint8Array(r.bytes as ArrayBuffer);
    return isSealed(b) ? parseEnvelope(b).refs : [];
  }

  /** Whether commit `sha` is stored encrypted (cloud-e2ee.md). */
  sealedCommit(sha: string): boolean {
    const b = this.small(sha, "commit");
    return !!b && isSealed(b);
  }

  /** Stored objects' sizes by id. */
  sizes(shas: string[]): Record<string, number> {
    const out: Record<string, number> = {};
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha, size FROM objects WHERE state = 1 AND sha IN (${part.map(() => "?").join(",")})`, ...part)) out[r.sha as string] = r.size as number;
    }
    return out;
  }

  // The pairing mailbox (keys.ts): in the account, gone with it, never in D1.
  openPair(id: string, session: string): PairBox | PairError { return openPair(this.sql, id, session); }
  postPair(id: string, msg: string, session: string): PairMessages | PairError { return postPair(this.sql, id, msg, session); }
  readPair(id: string, after: number): PairMessages | PairError { return readPair(this.sql, id, after); }
  closePair(id: string, session: string) { closePair(this.sql, id, session); }
  listPairs(): PairBoxes { return listPairs(this.sql); }

  /** A stored tree's items; throws when it isn't here. */
  tree(sha: string): Item[] {
    const b = this.small(sha, "tree");
    if (!b) throw new Missing(sha);
    return decodeTree(b);
  }

  /**
   * Whether a head may move from commit `expect` to commit `sha`: the commit
   * is here, its parent is `expect`, its format is one we read, and every
   * object it adds over its parent is stored. With the paths it changed and
   * how the tree's size and file count changed.
   */
  async verify(sha: string, expect: string | null, user?: string): Promise<Verified> {
    if (user) this.remember(user);
    const fetchTree = async (t: string): Promise<Item[]> => this.tree(t);
    try {
      const cb = this.small(sha, "commit");
      if (!cb) return { ok: false, code: "missing_objects", message: "the commit isn't stored", missing: [sha] };
      if (isSealed(cb)) return this.verifySealed(sha, expect, user);
      const c = decodeCommit(cb);
      if (c.parent !== expect) return { ok: false, code: "bad_object", message: "the commit's parent isn't the expected head" };
      if (c.format > P.format) return { ok: false, code: "upgrade_required", message: "the folder's format is newer than the service's" };
      const pb = c.parent ? this.small(c.parent, "commit") : null;
      if (c.parent && !pb) return { ok: false, code: "bad_object", message: "the parent commit isn't stored" };
      const oldTree = pb ? decodeCommit(pb).tree : null;
      let need: [string, Kind][];
      try { need = await introduced(c.tree, oldTree, fetchTree); }
      catch (e) { if (e instanceof Missing) return { ok: false, code: "missing_objects", message: "a tree isn't stored", missing: [e.sha] }; throw e; }
      const missing = this.missing([...new Set(need.map(([s]) => s))]);
      if (missing.length) return { ok: false, code: "missing_objects", message: `${missing.length} objects aren't stored`, missing: missing.slice(0, 100) };
      // In a commit now: a collection that releases what the person let go of may take it once
      // nothing reaches it (`epoch` 0, before any collection has reached it), not an upload still
      // on its way into a commit.
      const all = [...new Set([sha, ...need.map(([s]) => s)])];
      for (let i = 0; i < all.length; i += 90) {
        const part = all.slice(i, i + 90);
        this.sql.exec(`UPDATE objects SET epoch = 0 WHERE epoch IS NULL AND sha IN (${part.map(() => "?").join(",")})`, ...part);
      }
      const d = await diff(oldTree, c.tree, fetchTree);
      // The first older version: current files and history show apart within minutes, not at the first daily collection.
      if (c.parent && user && this.get("history") === null) await this.scheduleGc(user, 10 * 60_000);
      const changes = d.map(([path, , after]) => ({ path, sha: after?.sha ?? null, size: after?.size ?? 0 }));
      let bytes = 0, files = 0;
      for (const [, before, after] of d) { bytes += (after?.size ?? 0) - (before?.size ?? 0); files += (after ? 1 : 0) - (before ? 1 : 0); }
      if (this.get("dirty") !== 1) this.set("dirty", 1);   // a read, not a row written, on every commit after the first
      // A lot removed (a folder's pictures, the 回收站 emptied): current files and history show it within minutes.
      if (user && bytes < -BIG_REMOVAL) await this.scheduleGc(user, 10 * 60_000);
      return { ok: true, time: c.time, device_name: c.device_name, message: c.message, parent: c.parent, changes, bytes, files };
    } catch (e) {
      if (e instanceof BadObject) return { ok: false, code: "bad_object", message: e.message };
      throw e;
    }
  }

  /**
   * `verify` of each of `commits` in turn, each the next's parent, the first's `expect` (an encrypted
   * library's copied history, cloud-e2ee.md §8), in one call: one call a commit took about 90 ms
   * between the two Durable Objects, so a library of 700 commits went past the app's 60 s.
   * Their times (the service's), or the first one that doesn't pass.
   */
  async verifySealedChain(commits: string[], expect: string | null, user?: string): Promise<{ ok: true; times: number[] } | Extract<Verified, { ok: false }>> {
    if (user) this.remember(user);
    const times: number[] = [];
    let prev = expect;
    for (const c of commits) {
      const cb = this.small(c, "commit");
      if (!cb) return { ok: false, code: "missing_objects", message: "the commit isn't stored", missing: [c] };
      if (!isSealed(cb)) return { ok: false, code: "bad_object", message: "an encrypted library's commits are encrypted" };
      const v = await this.verifySealed(c, prev, user);
      if (!v.ok) return v;
      times.push(v.time);
      prev = c;
    }
    return { ok: true, times };
  }

  /**
   * `verify` for an encrypted library's commit, which can't be read: complete when everything it
   * reaches that `expect` doesn't is stored. No paths (the index of versions comes from the device),
   * the size by the new objects', the time the service's.
   */
  private async verifySealed(sha: string, expect: string | null, user?: string): Promise<Verified> {
    const { added, missing } = await introducedRefs(sha, expect, async (s) => this.refsOf(s));
    if (missing.length) return { ok: false, code: "missing_objects", message: `${missing.length} objects aren't stored`, missing: missing.slice(0, 100) };
    for (let i = 0; i < added.length; i += 90) {
      const part = added.slice(i, i + 90);
      this.sql.exec(`UPDATE objects SET epoch = 0 WHERE epoch IS NULL AND sha IN (${part.map(() => "?").join(",")})`, ...part);
    }
    let bytes = 0;
    for (let i = 0; i < added.length; i += 90) {
      const part = added.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT size FROM objects WHERE sha IN (${part.map(() => "?").join(",")})`, ...part)) bytes += r.size as number;
    }
    if (expect && user && this.get("history") === null) await this.scheduleGc(user, 10 * 60_000);
    if (this.get("dirty") !== 1) this.set("dirty", 1);
    return { ok: true, time: Date.now(), device_name: "", message: "", parent: expect, changes: [], bytes, files: 0, sealed: true };
  }

  /**
   * `/changes` of an encrypted library: no files to name, only `to`'s commit and the trees and
   * chunk lists it reaches that `from` doesn't (up to MAX_CHANGE_TREE_BYTES), then the device
   * compares the trees itself; small new blobs come with them as contents.
   */
  async changesSealed(from: string | null, to: string): Promise<{ objects: Small[]; blobs: string[] }> {
    const { added } = await introducedRefs(to, from, async (s) => this.refsOf(s));
    const nodes = this.getSmall(added).filter((o) => o.kind !== "blob");
    nodes.sort((a, b) => (a.sha === to ? -1 : b.sha === to ? 1 : a.bytes.byteLength - b.bytes.byteLength));
    const objects: Small[] = [];
    let size = 0;
    for (const o of nodes) { if (o.sha !== to && size + o.bytes.byteLength > MAX_CHANGE_TREE_BYTES) continue; size += o.bytes.byteLength; objects.push(o); }
    const kinds = this.kinds(added);
    return { objects, blobs: added.filter((s) => kinds[s] === "blob") };
  }

  /**
   * The files that differ between commits `from` and `to` (null: an empty
   * library), for `/changes`, with `to`'s commit and the trees it has that
   * `from` hasn't (up to MAX_CHANGE_TREE_BYTES), so the device can build on
   * it without fetching them. `changes` null when one of the commits isn't
   * stored here, or the difference is past MAX_CHANGE_TREES / MAX_CHANGES:
   * the device then compares the trees itself, as it always could.
   */
  async changes(from: string | null, to: string | null): Promise<{ changes: ChangedFile[] | null; objects: Small[] }> {
    const none = { changes: null, objects: [] };
    const commitOf = (c: string | null): Uint8Array | null | undefined => c === null ? null : this.small(c, "commit") ?? undefined;
    const read = new Map<string, Item[]>();
    const bytes = new Map<string, Uint8Array>();
    const fetch = async (t: string): Promise<Item[]> => {
      let items = read.get(t);
      if (items) return items;
      if (read.size >= MAX_CHANGE_TREES) throw new TooBig();
      const b = this.small(t, "tree");
      if (!b) throw new Missing(t);
      items = decodeTree(b);
      read.set(t, items); bytes.set(t, b);
      return items;
    };
    try {
      const ca = commitOf(from), cb = commitOf(to);
      if (ca === undefined || cb === undefined) return none;
      const a = ca ? decodeCommit(ca).tree : null, b = cb ? decodeCommit(cb).tree : null;
      const d = await diff(a, b, fetch);
      if (d.length > MAX_CHANGES) return none;
      const changes = d.map(([path, x, y]) => ({ path, before: x?.sha ?? null, sha: y?.sha ?? null, size: y?.size ?? 0, ...(y?.chunks ? { chunks: y.chunks } : {}) }));
      const objects: Small[] = [];
      if (cb && to) {
        objects.push({ sha: to, kind: "commit", bytes: cb.slice().buffer as ArrayBuffer });
        let size = cb.length;
        for (const [sha, kind] of b ? await introduced(b, a, fetch) : []) {
          const t = bytes.get(sha);
          if (kind !== "tree" || !t || size + t.length > MAX_CHANGE_TREE_BYTES) continue;
          size += t.length;
          objects.push({ sha, kind, bytes: t.slice().buffer as ArrayBuffer });
        }
      }
      return { changes, objects };
    } catch (e) {
      if (e instanceof TooBig || e instanceof Missing || e instanceof BadObject) return none;
      throw e;
    }
  }

  /**
   * The commit a restore writes: `target`'s tree on top of `parent`. `sha`
   * null when the head already has that tree. A few hundred bytes, stored
   * even on a full account so a restore always works.
   */
  async restoreCommit(target: string, parent: string | null, device: string, deviceName: string): Promise<{ ok: true; sha: string | null } | { ok: false; code: "not_found" | "bad_object"; message: string }> {
    const tb = this.small(target, "commit");
    if (!tb) return { ok: false, code: "not_found", message: "that version isn't stored" };
    // An encrypted library's commits are written and signed by a device: it restores itself (cloud-e2ee.md §9).
    if (isSealed(tb)) return { ok: false, code: "bad_object", message: "an encrypted library is restored by a device" };
    try {
      const t = decodeCommit(tb);
      if (parent) {
        const pb = this.small(parent, "commit");
        if (pb && decodeCommit(pb).tree === t.tree) return { ok: true, sha: null };
      }
      const bytes = encodeCommit({ v: OBJECT_VERSION, tree: t.tree, parent, device, device_name: deviceName, time: Date.now(), message: `Restored the version of ${new Date(t.time).toISOString()}`, enc: t.enc, format: t.format, app: "quiet-cloud" });
      const sha = await objectSha("commit", bytes);
      this.sql.exec("INSERT OR IGNORE INTO objects (sha, kind, size, state, bytes, created) VALUES (?, 'commit', ?, 1, ?, ?)", sha, bytes.length, bytes, Date.now());
      this.touch([t.tree]);
      return { ok: true, sha };
    } catch (e) {
      if (e instanceof BadObject) return { ok: false, code: "bad_object", message: e.message };
      throw e;
    }
  }

  /**
   * A token bucket per account: holds `capacity`, refills `capacity` every
   * `periodMs`. False when `name` is spent for now. Kept in memory and written to `meta` at most
   * once a minute: every request takes from one, and a row per request was the most a commit
   * wrote (history-and-sync.md §1.3). An object put away after a quiet spell picks up the
   * written state, so a restart gives back at most a minute's worth.
   */
  take(name: string, cost: number, capacity: number, periodMs: number): boolean {
    const t = Date.now();
    let b = this.buckets.get(name);
    if (!b) {
      const [tokens, at] = (this.get(`bucket:${name}`) as string | null)?.split(":").map(Number) ?? [capacity, t];
      b = { tokens, at, saved: t };
      this.buckets.set(name, b);
    }
    b.tokens = Math.min(capacity, b.tokens + ((t - b.at) / periodMs) * capacity);
    b.at = t;
    const ok = b.tokens >= cost;
    if (ok) b.tokens -= cost;
    if (t - b.saved >= 60_000) { this.set(`bucket:${name}`, `${b.tokens}:${t}`); b.saved = t; }
    return ok;
  }
  private buckets = new Map<string, { tokens: number; at: number; saved: number }>();

  // ---- Jobs: one alarm, several kinds of work, one step per alarm. ----

  /** The account's user id (a Durable Object doesn't know its own name), and its daily collection booked. */
  remember(user: string) {
    if (this.gone) return;
    if (this.get("user") === null) this.set("user", user);
    if (!this.gcKnown) {
      this.gcKnown = true;
      if (!this.job("gc")) { this.putJob("gc", Date.now() + DAY, { phase: "start" }); void this.schedule(); }
    }
  }

  job(name: JobName): { due: number; state: any } | null {
    const r = this.sql.exec("SELECT due, state FROM jobs WHERE name = ?", name).toArray()[0];
    return r ? { due: r.due as number, state: JSON.parse(r.state as string) } : null;
  }
  putJob(name: JobName, due: number, state: unknown) { this.sql.exec("INSERT OR REPLACE INTO jobs (name, due, state) VALUES (?, ?, ?)", name, due, JSON.stringify(state)); }
  dropJob(name: JobName) { this.sql.exec("DELETE FROM jobs WHERE name = ?", name); }
  jobs(): { name: string; due: number; state: any }[] { return this.gone ? [] : this.sql.exec("SELECT name, due, state FROM jobs").toArray().map((r) => ({ name: r.name as string, due: r.due as number, state: JSON.parse(r.state as string) })); }

  async schedule() {
    if (this.gone) return;
    const r = this.sql.exec("SELECT MIN(due) AS due FROM jobs").one().due as number | null;
    if (r === null) await this.ctx.storage.deleteAlarm();
    else {
      // Every commit of a new account asks (the first older version's collection): the alarm is written only when it moves.
      const at = Math.max(r, Date.now());
      if ((await this.ctx.storage.getAlarm()) !== at || r < Date.now()) await this.ctx.storage.setAlarm(at);
    }
  }

  /**
   * Garbage collection soon (after a library was removed for good) or at the next daily run.
   * `release`: what the person let go of (history cleared, a folder deleted for good) goes now,
   * not after the week's grace: objects once reached and reached no more are removed as soon as
   * they are found. A run under way already does it next, right after.
   * `pending`: what no commit ever reached (未完成的上传: an upload cut short, a first upload that never finished)
   * goes too, once 10 minutes old, rather than after the week: a folder deleted, or the person asking to clear it.
   */
  async scheduleGc(user: string, delayMs = 0, dirty = false, release = false, pending = false) {
    if (this.gone) return;
    this.remember(user);
    if (dirty || release || pending) this.set("dirty", 1);
    if (release || pending) this.set("release", 1);
    if (pending) this.set("release_pending", 1);
    const j = this.job("gc");
    const due = Date.now() + delayMs;
    if (!j) this.putJob("gc", due, { phase: "start" });
    else if (j.state.phase === "start" && j.due > due) this.putJob("gc", due, j.state);
    await this.schedule();
  }

  /**
   * The space said no to an upload: a collection soon (at most hourly), which lets go of 未完成的上传 if they are what
   * fills it (jobs.ts, `stuck`) — so an account a cut-short upload filled frees itself as soon as anything tries again.
   */
  async refused(user: string) {
    if (this.gone) return;
    const t = Date.now();
    if (t - (this.get("refused_at") ?? 0) < 3_600_000) return;
    this.set("refused_at", t);
    await this.scheduleGc(user, 0, true);
  }

  /** Versions of files in library `lib` whose history was cleared by file: collections pass over them in older commits. */
  forget(lib: string, entries: { path: string; sha: string }[]) {
    if (this.gone) return;
    const t = Date.now();
    for (const e of entries) this.sql.exec("INSERT OR REPLACE INTO gc_forget (lib, path, sha, at) VALUES (?, ?, ?, ?)", lib, e.path, e.sha, t);
  }

  /** Deleting the account (§5.5): everything else stops; idempotent. */
  async startPurge(user: string) {
    if (this.gone) return;
    this.remember(user);
    if (!this.job("purge")) this.putJob("purge", Date.now(), { phase: "start" });
    await this.schedule();
  }

  /** An export (§5.5) into `exports/<user>/<id>.zip`, its times read in `tz`; false while one is running or the account is being deleted. */
  async startExport(user: string, id: string, history: boolean, tz: Zone = null): Promise<boolean> {
    if (this.gone) return false;
    this.remember(user);
    if (this.job("purge") || this.job("export")) return false;
    this.putJob("export", Date.now(), { phase: "start", id, history, tz, key: `exports/${user}/${id}.zip` });
    await this.schedule();
    return true;
  }

  /** Libraries deleted more than 30 days ago, to remove for good; `now`: deleted for good by the person, at once. */
  async dropLibraries(user: string, ids: string[], now = false) {
    if (this.gone) return;
    this.remember(user);
    if (this.job("purge")) return;
    const j = this.job("drop");
    const libs = [...new Set([...(j?.state.libs ?? []), ...ids])];
    const at = [...new Set([...(j?.state.now ?? []), ...(now ? ids : [])])];
    this.putJob("drop", Date.now(), { libs, now: at });
    await this.schedule();
  }

  async alarm() {
    if (this.gone) return;
    if (this.running) { await this.ctx.storage.setAlarm(Date.now() + 1000); return; }
    const user = this.get("user") as string | null;
    if (!user) return;
    this.running = true;
    try {
      const t = Date.now();
      const due = new Map(this.sql.exec("SELECT name, due, state FROM jobs WHERE due <= ?", t).toArray().map((r) => [r.name as JobName, JSON.parse(r.state as string)]));
      const name = (Object.keys(JOBS) as JobName[]).find((n) => due.has(n));
      if (name) {
        const state = due.get(name);
        let next: Step;
        try { next = await JOBS[name](this, user, state); }
        catch (e) {
          console.error(`job ${name}`, e);
          if (this.gone) return;
          const errors = (state.errors ?? 0) + 1;
          next = errors >= 8 && name === "export" ? await JOBS.export(this, user, { ...state, phase: "fail" }) : { state: { ...state, errors }, due: t + Math.min(3_600_000, 15_000 * 2 ** errors) };
        }
        if (this.gone) return;
        if (next === "gone") { await this.wipe(); return; }
        if (next === null) this.dropJob(name);
        else this.putJob(name, next.due ?? Date.now(), next.state);
      }
    } finally { this.running = false; }
    await this.schedule();
  }

  /** The last step of deleting the account: this object's own storage. */
  private async wipe() {
    this.gone = true;
    await this.ctx.storage.deleteAlarm();
    await this.ctx.storage.deleteAll();
  }

  /** For tests: rows in a table of this object. */
  count(table: string): number { return this.gone ? 0 : this.sql.exec(`SELECT COUNT(*) AS n FROM ${table.replace(/\W/g, "")}`).one().n as number; }
}

export class Missing extends Error { constructor(public sha: string) { super(sha); } }
class TooBig extends Error {}
