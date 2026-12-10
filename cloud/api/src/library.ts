// One Durable Object per library (docs/design/cloud-sync.md §5.1): its
// head, moved only by compare-and-swap (one at a time, as calls to one
// object are), its commit log, and the devices listening for changes on
// hibernating WebSockets. Each log row also keeps the size and file count
// of its commit's tree, so the account page and a restore know them
// without walking the tree.

import { DurableObject } from "cloudflare:workers";
import { CAPS_CHANGES, CAPS_PEERS, P, type Fed, type Head, type Live, type LogEntry } from "../../shared/api";
import type { Env } from "./env";
import type { PathChange } from "./account";
import { pull } from "./pull";
import * as versions from "./versions";

export type Moved =
  | { ok: true; head: Head; entry: LogEntry; changes: PathChange[]; bytes: number; files: number }
  | { ok: false; code: "head_moved" | "missing_objects" | "bad_object" | "upgrade_required" | "rate_limited" | "not_found"; message: string; head?: Head; missing?: string[]; retry_after?: number };

/** What thinning (§5.2) left: every commit still in the log, the head first, and the seqs it removed. */
/**
 * What thinning left: `retained` newest first; `recent` the head, every commit since `since` and
 * the newest one before it (the files as they stood then), so what none of them has was deleted
 * before `since`; `seq` the head's.
 */
export interface Thinned { head: string | null; retained: string[]; recent: string[]; seq: number; removed: number[] }

/** Contents sent along with a head on the live feed, and the most a message may be (a WebSocket message is at most 1 MiB). */
const LIVE_INLINE_BYTES = 256 * 1024, LIVE_MAX_BYTES = 1000 * 1024;

const HOUR = 3_600_000, DAY = 24 * HOUR;

/**
 * Which log rows the retention rule keeps (§5.2): the head, every commit of
 * the last 30 days, the newest of each hour up to a year, the newest of each
 * day beyond. `rows` newest first, `at` the server's time of the move.
 */
export function thin(rows: { seq: number; at: number }[], now: number): { keep: number[]; drop: number[] } {
  const keep: number[] = [], drop: number[] = [];
  const seen = new Set<string>();
  rows.forEach((r, i) => {
    let bucket: string | null = null;
    if (i > 0 && r.at < now - 30 * DAY) bucket = r.at < now - 365 * DAY ? `d${Math.floor(r.at / DAY)}` : `h${Math.floor(r.at / HOUR)}`;
    if (bucket === null || !seen.has(bucket)) { if (bucket) seen.add(bucket); keep.push(r.seq); }
    else drop.push(r.seq);
  });
  return { keep, drop };
}

export class Library extends DurableObject<Env> {
  sql: SqlStorage;
  private gone = false;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS log (
        seq INTEGER PRIMARY KEY, commit_sha TEXT NOT NULL, parent TEXT, time INTEGER NOT NULL,
        device_name TEXT NOT NULL, message TEXT NOT NULL, device TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v);`);
    const cols = new Set(this.sql.exec("PRAGMA table_info(log)").toArray().map((r) => r.name as string));
    if (!cols.has("bytes")) this.sql.exec("ALTER TABLE log ADD COLUMN bytes INTEGER NOT NULL DEFAULT 0; ALTER TABLE log ADD COLUMN files INTEGER NOT NULL DEFAULT 0;");
    this.sql.exec("CREATE INDEX IF NOT EXISTS log_commit ON log(commit_sha)");
    versions.create(this.sql);
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair(JSON.stringify({ type: "ping" }), JSON.stringify({ type: "pong" })));
  }

  /**
   * The history index came here from D1 (versions.ts): once per library, its rows there are copied in before anything
   * reads or writes it, with no other call in between. `lib` is this library's id, which a Durable Object doesn't know.
   */
  private async ready(lib: string) {
    if (this.indexed || this.gone) return;
    if (this.get("versions") === 1) { this.indexed = true; return; }
    await this.ctx.blockConcurrencyWhile(async () => {
      if (this.get("versions") === 1) return;
      let after: [string, number] = ["", -1];
      for (;;) {
        const rows = (await this.env.DB.prepare("SELECT path, seq, commit_sha, sha, size, time, device_name FROM file_versions WHERE library_id = ? AND (path, seq) > (?, ?) ORDER BY path, seq LIMIT 5000")
          .bind(lib, after[0], after[1]).all<any>()).results;
        for (const r of rows) this.sql.exec("INSERT OR IGNORE INTO file_versions (path, seq, commit_sha, sha, size, time, device_name) VALUES (?, ?, ?, ?, ?, ?, ?)", r.path, r.seq, r.commit_sha, r.sha, r.size, r.time, r.device_name);
        if (rows.length < 5000) break;
        after = [rows[rows.length - 1].path, rows[rows.length - 1].seq];
      }
      this.set("versions", 1);
    });
    this.indexed = true;
  }
  private indexed = false;

  private get(k: string): any { return this.sql.exec("SELECT v FROM meta WHERE k = ?", k).toArray()[0]?.v ?? null; }
  private set(k: string, v: unknown) { this.sql.exec("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)", k, v); }

  head(): Head {
    if (this.gone) return { commit: null, seq: 0 };
    const r = this.sql.exec("SELECT seq, commit_sha FROM log ORDER BY seq DESC LIMIT 1").toArray()[0];
    return r ? { commit: r.commit_sha as string, seq: r.seq as number } : { commit: null, seq: 0 };
  }

  /** The library's owner, set by its first head move; another account's calls are refused. */
  private owns(user: string): boolean {
    const owner = this.get("user");
    return owner === null || owner === user;
  }

  /** Moves the head from `expect` to `commit` once the account confirms the commit is whole. */
  async move(lib: string, user: string, expect: string | null, commit: string, device: string, enc = "none"): Promise<Moved> {
    if (this.gone) return { ok: false, code: "not_found", message: "no such library" };
    await this.ready(lib);
    if (!this.owns(user)) return { ok: false, code: "bad_object", message: "not this account's library" };
    if (this.get("user") === null) this.set("user", user);
    const head = this.head();
    if (head.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head };
    // At most COMMITS_PER_WINDOW head moves per window.
    const since = Date.now() - P.commit_window_seconds * 1000;
    const recent = this.sql.exec("SELECT COUNT(*) AS n, MIN(at) AS first FROM log WHERE at > ?", since).one();
    if ((recent.n as number) >= P.commits_per_window) {
      const wait = Math.max(1, Math.ceil(((recent.first as number) - since) / 1000));
      return { ok: false, code: "rate_limited", message: "too many changes at once", retry_after: wait };
    }
    const account = this.env.ACCOUNT.get(this.env.ACCOUNT.idFromName(user));
    const v = await account.verify(commit, expect, user);
    if (!v.ok) return { ok: false, code: v.code, message: v.message, missing: v.missing };
    // An encrypted library takes only encrypted commits, a plaintext one only plaintext (cloud-e2ee.md §7):
    // a device that lost its keys, or an older app, can't put plaintext back into an encrypted library.
    // This object's own flag decides (D1's row is written after it, and may lag a cut-short switch).
    const x1 = enc === "x1" || this.get("enc") === "x1";
    if (!!v.sealed !== x1) return { ok: false, code: "bad_object", message: x1 ? "this library is end-to-end encrypted" : "this library isn't end-to-end encrypted" };
    // The head may have moved while the account was checking (calls interleave at awaits).
    const now = this.head();
    if (now.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head: now };
    const prev = this.sql.exec("SELECT bytes, files FROM log WHERE seq = ?", now.seq).toArray()[0];
    const bytes = Math.max(0, ((prev?.bytes as number) ?? 0) + v.bytes), files = Math.max(0, ((prev?.files as number) ?? 0) + v.files);
    const seq = now.seq + 1;
    this.sql.exec("INSERT INTO log (seq, commit_sha, parent, time, device_name, message, device, at, bytes, files) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      seq, commit, v.parent, v.time, v.device_name, v.message, device, Date.now(), bytes, files);
    versions.record(this.sql, seq, commit, v.time, v.device_name, v.changes);
    const moved: Head = { commit, seq };
    const msg = JSON.stringify({ type: "head", ...moved } satisfies Live), fed: WebSocket[] = [];
    for (const ws of this.ctx.getWebSockets()) {
      const tags = this.ctx.getTags(ws);
      if (tags.includes(`device:${device}`)) continue;
      if (tags.includes(`caps:${CAPS_CHANGES}`)) { fed.push(ws); continue; }
      try { ws.send(msg); } catch { /* closing */ }
    }
    // After answering: the pushing device isn't kept waiting for the others' contents.
    if (fed.length) this.ctx.waitUntil(this.feed(fed, account, user, moved, v.parent, msg));
    return { ok: true, head: moved, entry: { seq, commit, parent: v.parent, time: v.time, device_name: v.device_name, message: v.message }, changes: v.changes, bytes, files };
  }

  /**
   * A plaintext library swapped for its encrypted copy (cloud-e2ee.md §8): `commits` (oldest first,
   * the new head last) each complete over the one before, the head still `expect`. The encrypted
   * chain is appended to the log, then the plaintext entries and their history index are dropped.
   * Returns the head and the plaintext commits let go of; the caller marks the library and has the
   * account collect what nothing reaches any more.
   */
  async encrypt(lib: string, user: string, expect: string | null, commits: string[], device: string, times: number[] = []): Promise<Moved | { ok: true; head: Head; dropped: number }> {
    if (this.gone) return { ok: false, code: "not_found", message: "no such library" };
    await this.ready(lib);
    if (!this.owns(user)) return { ok: false, code: "bad_object", message: "not this account's library" };
    // Switched already (a call cut short before D1 was written): the same answer, so the caller finishes the switch.
    if (this.get("enc") === "x1") return { ok: true, head: this.head(), dropped: 0 };
    if (this.get("user") === null) this.set("user", user);
    const head = this.head();
    if (head.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head };
    const account = this.env.ACCOUNT.get(this.env.ACCOUNT.idFromName(user));
    let prev: string | null = null;
    const checked: { commit: string; time: number; parent: string | null }[] = [];
    for (const c of commits) {
      const v = await account.verify(c, prev, user);
      if (!v.ok) return { ok: false, code: v.code, message: v.message, missing: v.missing };
      if (!v.sealed) return { ok: false, code: "bad_object", message: "an encrypted library's commits are encrypted" };
      checked.push({ commit: c, time: v.time, parent: prev });
      prev = c;
    }
    const now = this.head();
    if (now.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head: now };
    const old = this.sql.exec("SELECT seq FROM log").toArray().map((r) => r.seq as number);
    let seq = now.seq;
    // Each copy keeps the time its original came in (`at`), so thinning treats the history as it did.
    const t = Date.now();
    const at = (i: number) => { const x = times[i]; return Number.isFinite(x) && x > 0 && x <= t ? x : t; };
    checked.forEach((c, i) => this.sql.exec("INSERT INTO log (seq, commit_sha, parent, time, device_name, message, device, at, bytes, files) VALUES (?, ?, ?, ?, '', '', ?, ?, 0, 0)", ++seq, c.commit, c.parent, c.time, device, at(i)));
    for (let i = 0; i < old.length; i += 90) { const part = old.slice(i, i + 90); this.sql.exec(`DELETE FROM log WHERE seq IN (${part.map(() => "?").join(",")})`, ...part); }
    // Every plaintext version row, those of commits the log let go of before included (paths, sizes, device names).
    this.sql.exec("DELETE FROM file_versions");
    this.set("enc", "x1");
    const moved: Head = { commit: prev, seq };
    const msg = JSON.stringify({ type: "head", ...moved } satisfies Live);
    for (const ws of this.ctx.getWebSockets()) try { ws.send(msg); } catch { /* closing */ }
    return { ok: true, head: moved, dropped: old.length };
  }

  /** Sends `moved` to devices that take it with its changes ([`Fed`]); the plain head when that can't be. */
  private async feed(to: WebSocket[], account: DurableObjectStub<import("./account").Account>, user: string, moved: Head, from: string | null, plain: string) {
    let out: Uint8Array | string = plain;
    try {
      const b = await pull(this.env, user, account, moved, from, moved.commit, LIVE_INLINE_BYTES, { from } satisfies Partial<Fed>);
      if (b.length <= LIVE_MAX_BYTES) out = b;
    } catch { /* the plain head: the device pulls as before */ }
    for (const ws of to) try { ws.send(out); } catch { /* closing */ }
  }

  /**
   * Restores the whole library to `commit` (§5.2): a new commit on top of the
   * head whose tree is that commit's, so history is never rewritten. Only a
   * commit in this library's log can be restored.
   */
  async restore(lib: string, user: string, commit: string, device: string, deviceName: string): Promise<Moved | { ok: true; head: Head; unchanged: true }> {
    if (this.gone || this.get("user") === null || !this.owns(user)) return { ok: false, code: "not_found", message: "no such library" };
    if (!this.sql.exec("SELECT 1 FROM log WHERE commit_sha = ? LIMIT 1", commit).toArray().length)
      return { ok: false, code: "not_found", message: "that version isn't in this library's history" };
    const head = this.head();
    const account = this.env.ACCOUNT.get(this.env.ACCOUNT.idFromName(user));
    const made = await account.restoreCommit(commit, head.commit, device, deviceName);
    if (!made.ok) return { ok: false, code: made.code, message: made.message };
    if (made.sha === null) return { ok: true, head, unchanged: true };
    return this.move(lib, user, head.commit, made.sha, device);
  }

  log(before: number, limit: number): LogEntry[] {
    if (this.gone) return [];
    return this.sql.exec("SELECT seq, commit_sha, parent, time, device_name, message FROM log WHERE seq < ? ORDER BY seq DESC LIMIT ?", before, limit)
      .toArray().map((r) => ({ seq: r.seq as number, commit: r.commit_sha as string, parent: r.parent as string | null, time: r.time as number, device_name: r.device_name as string, message: r.message as string }));
  }

  /** Every commit in the log, oldest first, with its time: for an export with history. */
  commits(user: string): { commit: string; time: number }[] {
    if (this.gone || !this.owns(user)) return [];
    return this.sql.exec("SELECT commit_sha, time FROM log ORDER BY seq").toArray().map((r) => ({ commit: r.commit_sha as string, time: r.time as number }));
  }

  /** Applies the retention rule and lists what is left, for garbage collection. */
  async thin(lib: string, user: string, now: number, since = now): Promise<Thinned> {
    if (this.gone || !this.owns(user)) return { head: null, retained: [], recent: [], seq: 0, removed: [] };
    await this.ready(lib);
    const rows = this.sql.exec("SELECT seq, at FROM log ORDER BY seq DESC").toArray() as { seq: number; at: number }[];
    const { drop } = thin(rows, now);
    for (let i = 0; i < drop.length; i += 90) {
      const part = drop.slice(i, i + 90);
      this.sql.exec(`DELETE FROM log WHERE seq IN (${part.map(() => "?").join(",")})`, ...part);
    }
    versions.dropSeqs(this.sql, drop);
    const left = this.sql.exec("SELECT seq, commit_sha, at FROM log ORDER BY seq DESC").toArray();
    const retained = left.map((r) => r.commit_sha as string);
    const before = left.findIndex((r) => (r.at as number) < since);
    const recent = before < 0 ? retained : retained.slice(0, before + 1);
    return { head: retained[0] ?? null, retained, recent, seq: (left[0]?.seq as number) ?? 0, removed: drop };
  }

  /**
   * 清除历史版本: every commit but the head leaves the log (`before`: only those that came before then, on the
   * server's clock), so only the files those left have are kept (the next collection removes the rest). The
   * seqs removed, and the first seq kept after them, for the history index.
   */
  async clearHistory(lib: string, user: string, before?: number): Promise<{ head: string | null; removed: number[]; kept: number }> {
    if (this.gone || !this.owns(user)) return { head: null, removed: [], kept: 0 };
    await this.ready(lib);
    const top = this.sql.exec("SELECT seq, commit_sha FROM log ORDER BY seq DESC LIMIT 1").toArray()[0];
    if (!top) return { head: null, removed: [], kept: 0 };
    const cut = before ?? Number.MAX_SAFE_INTEGER;
    const removed = this.sql.exec("SELECT seq FROM log WHERE seq < ? AND at < ?", top.seq, cut).toArray().map((r) => r.seq as number);
    this.sql.exec("DELETE FROM log WHERE seq < ? AND at < ?", top.seq, cut);
    const last = removed.length ? Math.max(...removed) : 0;
    const kept = (this.sql.exec("SELECT MIN(seq) AS s FROM log WHERE seq > ?", last).one().s as number | null) ?? (top.seq as number);
    if (removed.length) versions.cleared(this.sql, last, kept);
    return { head: top.commit_sha as string, removed, kept };
  }

  /** For each time, where clearing the history before it would cut: the last seq it removes (0: none) and the first it keeps. */
  cuts(times: number[]): { b: number; r: number }[] {
    if (this.gone) return times.map(() => ({ b: 0, r: 0 }));
    const top = (this.sql.exec("SELECT MAX(seq) AS s FROM log").one().s as number | null) ?? 0;
    return times.map((t) => {
      const b = (this.sql.exec("SELECT MAX(seq) AS s FROM log WHERE seq < ? AND at < ?", top, t).one().s as number | null) ?? 0;
      const r = (this.sql.exec("SELECT MIN(seq) AS s FROM log WHERE seq > ?", b).one().s as number | null) ?? top;
      return { b, r };
    });
  }

  /** A file's versions, newest first (`POST …/history`). */
  async history(lib: string, user: string, path: string) {
    if (this.gone || !this.owns(user)) return [];
    await this.ready(lib);
    return versions.history(this.sql, path);
  }

  /** 云端空间's figures for this folder; for one deleted (`deleted`), no figures for clearing by age. */
  async space(lib: string, user: string, deleted: boolean) {
    if (this.gone) return versions.none();
    await this.ready(lib);
    if (!this.owns(user)) return versions.none();
    const t = Date.now();
    return versions.space(this.sql, deleted ? [] : this.cuts([t - 7 * DAY, t - 30 * DAY, t - 90 * DAY]));
  }

  /** 云端空间's list of this folder's files, history or duplicates. */
  async files(lib: string, user: string, q: Record<string, string | null>) {
    if (this.gone) return { total: 0, items: [] };
    await this.ready(lib);
    if (!this.owns(user)) return { total: 0, items: [] };
    return versions.files(this.sql, q);
  }

  /** 清除历史版本 by file: what the collection is to pass over (versions.clearFiles). */
  async clearFiles(lib: string, user: string, b: { paths: string[]; deleted: boolean; internal: boolean }) {
    if (this.gone || !this.owns(user)) return [];
    await this.ready(lib);
    return versions.clearFiles(this.sql, b);
  }

  /** Files whose space a collection let go of (versions.expire). */
  async expire(lib: string, user: string, paths: { path: string; seq: number }[]) {
    if (this.gone || !this.owns(user)) return;
    await this.ready(lib);
    versions.expire(this.sql, paths);
  }

  /** Removes everything: the library was deleted for good, or its account was. */
  async purge(user: string): Promise<boolean> {
    if (!this.gone && !this.owns(user)) return false;
    for (const ws of this.ctx.getWebSockets()) { try { ws.close(4410, "deleted"); } catch { /* closed */ } }
    await this.ctx.storage.deleteAlarm();
    await this.ctx.storage.deleteAll();
    this.gone = true;
    return true;
  }

  /** Those sessions were ended (ops.revokeSessions): their feeds close, and coming back takes a sign-in. */
  signedOut(sessions: string[]) {
    const tags = new Set(sessions.map((s) => `session:${s}`));
    for (const ws of this.ctx.getWebSockets()) {
      if (this.ctx.getTags(ws).some((t) => tags.has(t))) try { ws.close(4401, "signed out"); } catch { /* closed */ }
    }
  }

  /** The live feed: a WebSocket tagged with the device and the session, so its own moves aren't echoed back. */
  async fetch(req: Request): Promise<Response> {
    if (req.headers.get("Upgrade") !== "websocket") return new Response("expected a WebSocket", { status: 426 });
    const q = new URL(req.url).searchParams;
    const [client, server] = Object.values(new WebSocketPair());
    const caps = (q.get("caps") ?? "").split(",").filter((c) => c === CAPS_CHANGES || c === CAPS_PEERS).map((c) => `caps:${c}`);
    this.ctx.acceptWebSocket(server, [`device:${q.get("device") ?? ""}`, `session:${q.get("session") ?? ""}`, ...caps]);
    server.send(JSON.stringify({ type: "head", ...this.head() } satisfies Live));
    this.peers();
    // A browser carrying its token in the subprotocol (a self-hosted server's web client) is answered in kind.
    const sub = (req.headers.get("Sec-WebSocket-Protocol") ?? "").split(",").map((x) => x.trim()).includes("quiet");
    return new Response(null, { status: 101, webSocket: client, ...(sub ? { headers: { "Sec-WebSocket-Protocol": "quiet" } } : {}) });
  }

  async webSocketMessage(ws: WebSocket, m: string | ArrayBuffer) {
    if (m === JSON.stringify({ type: "ping" })) ws.send(JSON.stringify({ type: "pong" }));
  }

  async webSocketClose(ws: WebSocket, code: number) { try { ws.close(code, "bye"); } catch { /* already */ } this.peers(ws); }

  /** Tells each feed that asked (`caps:peers`) how many other devices have one open (`gone`: closing, not counted). */
  private peers(gone?: WebSocket) {
    const open = this.ctx.getWebSockets().filter((ws) => ws !== gone && ws.readyState !== WebSocket.CLOSING && ws.readyState !== WebSocket.CLOSED);
    const device = (ws: WebSocket) => this.ctx.getTags(ws).find((t) => t.startsWith("device:")) ?? "";
    const all = new Set(open.map(device));
    for (const ws of open) {
      if (!this.ctx.getTags(ws).includes(`caps:${CAPS_PEERS}`)) continue;
      const devices = all.size - (all.has(device(ws)) ? 1 : 0);
      try { ws.send(JSON.stringify({ type: "peers", devices } satisfies Live)); } catch { /* closing */ }
    }
  }
}
