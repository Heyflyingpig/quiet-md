// End-to-end encryption's keys (docs/design/cloud-e2ee.md §6, §7): the account's device list, the
// root key's boxes, each library's key boxes and the pairing mailbox. The service keeps them for
// the devices and checks only their shape and order: records are signed and boxes sealed by the
// devices, which verify them; nothing here can read a library.

import type { AppendKey, KeyBox, KeyBoxes, KeyLog, LibraryKey, LibraryKeys, PairBox, PairBoxes, PairMessages, PutKeyBoxes } from "../../shared/api";
import type { Env } from "./env";
import { body, fail, now } from "./http";

/** A record, box or pairing message, at most (a rotation's record carries a box per library). */
export const MAX_KEY_BYTES = 256 * 1024;
const PAIR_MS = 10 * 60_000, PAIR_MESSAGES = 16;

const text = (v: unknown, max = MAX_KEY_BYTES): v is string => typeof v === "string" && v.length > 0 && v.length <= max;
const epoch = (v: unknown): v is number => Number.isSafeInteger(v) && (v as number) >= 0 && (v as number) < 2 ** 32;
const recipient = (v: unknown): v is string => typeof v === "string" && /^[0-9a-f]{16,128}$/.test(v);

export async function keyLog(env: Env, user: string, after: number): Promise<KeyLog> {
  const rows = (await env.DB.prepare("SELECT seq, body FROM key_log WHERE user_id = ? AND seq > ? ORDER BY seq LIMIT 1000").bind(user, after).all<any>()).results;
  return { records: rows.map((r) => ({ seq: r.seq as number, body: r.body as string })) };
}

/** Appends one record right after the last; two devices appending at once: one gets `head_moved`. */
export async function appendKey(env: Env, user: string, req: Request): Promise<KeyLog> {
  const b = await body<AppendKey>(req);
  if (!b || !Number.isSafeInteger(b.seq) || b.seq < 1 || !text(b.body)) fail("bad_request", "seq and body");
  const last = (await env.DB.prepare("SELECT MAX(seq) AS n FROM key_log WHERE user_id = ?").bind(user).first<any>())?.n ?? 0;
  if (b.seq !== last + 1) fail("head_moved", "the device list moved on", { head: { commit: null, seq: last } });
  try { await env.DB.prepare("INSERT INTO key_log (user_id, seq, body, created_at) VALUES (?, ?, ?, ?)").bind(user, b.seq, b.body, now()).run(); }
  catch { fail("head_moved", "the device list moved on"); }
  return keyLog(env, user, b.seq - 1);
}

export async function keyBoxes(env: Env, user: string): Promise<KeyBoxes> {
  const rows = (await env.DB.prepare("SELECT epoch, recipient, box FROM key_boxes WHERE user_id = ? ORDER BY epoch, recipient").bind(user).all<any>()).results;
  return { boxes: rows.map((r) => ({ epoch: r.epoch as number, recipient: r.recipient as string, box: r.box as string })) };
}

export async function putKeyBoxes(env: Env, user: string, req: Request): Promise<KeyBoxes> {
  const b = await body<PutKeyBoxes>(req);
  const boxes = b?.boxes ?? [], remove = b?.remove ?? [];
  if (!Array.isArray(boxes) || !Array.isArray(remove) || boxes.length + remove.length > 100) fail("bad_request", "boxes and remove: up to 100");
  if (!boxes.every((x: KeyBox) => epoch(x?.epoch) && recipient(x?.recipient) && text(x?.box, 64 * 1024))) fail("bad_request", "a box");
  if (!remove.every((x) => epoch(x?.epoch) && recipient(x?.recipient))) fail("bad_request", "a box to remove");
  const t = now();
  await env.DB.batch([
    ...boxes.map((x) => env.DB.prepare("INSERT OR REPLACE INTO key_boxes (user_id, epoch, recipient, box, created_at) VALUES (?, ?, ?, ?, ?)").bind(user, x.epoch, x.recipient, x.box, t)),
    ...remove.map((x) => env.DB.prepare("DELETE FROM key_boxes WHERE user_id = ? AND epoch = ? AND recipient = ?").bind(user, x.epoch, x.recipient)),
  ]);
  return keyBoxes(env, user);
}

export async function libraryKeys(env: Env, lib: string): Promise<LibraryKeys> {
  const rows = (await env.DB.prepare("SELECT epoch, box FROM library_keys WHERE library_id = ? ORDER BY epoch").bind(lib).all<any>()).results;
  return { keys: rows.map((r) => ({ epoch: r.epoch as number, box: r.box as string })) };
}

export function checkLibraryKeys(keys: unknown): LibraryKey[] {
  if (!Array.isArray(keys) || keys.length > 100 || !keys.every((k) => epoch(k?.epoch) && text(k?.box, 4096))) fail("bad_request", "keys: up to 100 of {epoch, box}");
  return keys as LibraryKey[];
}

/** Stores a library's key boxes; one already there for an epoch is kept (a key never changes within its epoch). */
export async function putLibraryKeys(env: Env, lib: string, keys: LibraryKey[]): Promise<LibraryKeys> {
  const t = now();
  if (keys.length) await env.DB.batch(keys.map((k) => env.DB.prepare("INSERT OR IGNORE INTO library_keys (library_id, epoch, box, created_at) VALUES (?, ?, ?, ?)").bind(lib, k.epoch, k.box, t)));
  return libraryKeys(env, lib);
}

// ---- The pairing mailbox (§6.3), kept in the account's Durable Object ----
// Its calls answer an error code rather than throw: an error thrown in a Durable Object reaches
// the Worker as a plain Error; `pairAnswer` turns it into the API's.

export type PairError = { error: "not_found" | "rate_limited" | "bad_request" | "forbidden" };
export function pairAnswer<T>(r: T | PairError): T {
  if (r && typeof r === "object" && "error" in r) {
    const e = (r as PairError).error;
    return fail(e, e === "not_found" ? "no such pairing, or it ran out" : e === "rate_limited" ? "too many pairings or messages" : e === "forbidden" ? "this pairing is between two other devices" : "body", e === "rate_limited" ? { retry_after: 60 } : {});
  }
  return r as T;
}

export function pairTables(sql: SqlStorage) {
  sql.exec(`CREATE TABLE IF NOT EXISTS pair_boxes (id TEXT PRIMARY KEY, expires INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS pair_messages (id TEXT NOT NULL, n INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY (id, n));`);
  // A mailbox is between the session that opened it and the first other session to write, each in one
  // role ("h:" or "n:"): a third session (a stolen one) can't slip a message in (cloud-e2ee.md §6.3).
  for (const c of ["owner TEXT", "owner_role TEXT", "peer TEXT", "peer_role TEXT"]) {
    try { sql.exec(`ALTER TABLE pair_boxes ADD COLUMN ${c}`); } catch { /* there already */ }
  }
}

export function openPair(sql: SqlStorage, id: string, session: string): PairBox | PairError {
  const t = Date.now();
  sql.exec("DELETE FROM pair_messages WHERE id IN (SELECT id FROM pair_boxes WHERE expires < ?)", t);
  sql.exec("DELETE FROM pair_boxes WHERE expires < ?", t);
  // One open pairing per session: a new one replaces what this session left (an app killed mid-pairing
  // and opened again), so five stale ones don't lock the account out until they run out.
  sql.exec("DELETE FROM pair_messages WHERE id IN (SELECT id FROM pair_boxes WHERE owner = ?)", session);
  sql.exec("DELETE FROM pair_boxes WHERE owner = ?", session);
  if ((sql.exec("SELECT COUNT(*) AS n FROM pair_boxes").one().n as number) >= 5) return { error: "rate_limited" };
  sql.exec("INSERT INTO pair_boxes (id, expires, owner) VALUES (?, ?, ?)", id, t + PAIR_MS, session);
  return { id, expires: t + PAIR_MS };
}

const live = (sql: SqlStorage, id: string) => {
  const r = sql.exec("SELECT expires FROM pair_boxes WHERE id = ?", id).toArray()[0];
  return !!r && (r.expires as number) >= Date.now();
};

export function postPair(sql: SqlStorage, id: string, msg: string, session: string): PairMessages | PairError {
  if (!live(sql, id)) return { error: "not_found" };
  if (!text(msg, 64 * 1024)) return { error: "bad_request" };
  const role = msg.slice(0, 2);
  if (role !== "h:" && role !== "n:") return { error: "bad_request" };
  const b = sql.exec("SELECT owner, owner_role, peer, peer_role FROM pair_boxes WHERE id = ?", id).one() as { owner: string | null; owner_role: string | null; peer: string | null; peer_role: string | null };
  const other = (r: string | null) => r !== null && r === role;
  if (b.owner === session || b.owner === null) {
    if (b.owner_role !== null ? b.owner_role !== role : other(b.peer_role)) return { error: "forbidden" };
    if (b.owner_role === null) sql.exec("UPDATE pair_boxes SET owner = ?, owner_role = ? WHERE id = ?", session, role, id);
  } else if (b.peer === null || b.peer === session) {
    if (b.peer_role !== null ? b.peer_role !== role : other(b.owner_role)) return { error: "forbidden" };
    if (b.peer === null) sql.exec("UPDATE pair_boxes SET peer = ?, peer_role = ? WHERE id = ?", session, role, id);
  } else return { error: "forbidden" };
  const n = (sql.exec("SELECT COUNT(*) AS n FROM pair_messages WHERE id = ?", id).one().n as number) + 1;
  if (n > PAIR_MESSAGES) return { error: "rate_limited" };
  sql.exec("INSERT INTO pair_messages (id, n, body) VALUES (?, ?, ?)", id, n, msg);
  return { messages: [{ n, body: msg }] };
}

export function readPair(sql: SqlStorage, id: string, after: number): PairMessages | PairError {
  if (!live(sql, id)) return { error: "not_found" };
  return { messages: sql.exec("SELECT n, body FROM pair_messages WHERE id = ? AND n > ? ORDER BY n", id, after).toArray().map((r) => ({ n: r.n as number, body: r.body as string })) };
}

/** The account's pairings still open, newest first: a device typing a code finds the mailbox here. */
export function listPairs(sql: SqlStorage): PairBoxes {
  return { pairings: sql.exec("SELECT id, expires FROM pair_boxes WHERE expires >= ? ORDER BY expires DESC", Date.now()).toArray().map((r) => ({ id: r.id as string, expires: r.expires as number })) };
}

export function closePair(sql: SqlStorage, id: string, session: string) {
  const b = sql.exec("SELECT owner, peer FROM pair_boxes WHERE id = ?", id).toArray()[0];
  if (b && b.owner !== session && b.peer !== session && b.owner !== null) return;
  sql.exec("DELETE FROM pair_messages WHERE id = ?", id);
  sql.exec("DELETE FROM pair_boxes WHERE id = ?", id);
}
