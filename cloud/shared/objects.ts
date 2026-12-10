// The objects a library is made of (docs/design/cloud-sync.md §2), the same
// as crates/core/src/remote/cloud/object.rs: test/objects.test.ts checks both
// against shared/vectors.json. An object's id is SHA-1 over
// "<kind> <length>\0" and its bytes (git's, so a blob's id is git's).

import protocol from "./protocol.json";

export type Kind = "blob" | "tree" | "commit" | "chunks";
export const KINDS: readonly Kind[] = ["blob", "tree", "commit", "chunks"];
export const isKind = (s: string | null | undefined): s is Kind => KINDS.includes(s as Kind);

/** One entry of a tree. Key order is the encoding's: keep it. */
export interface Item {
  name: string;
  kind: "file" | "dir";
  /** A file's blob id (the whole file's, also when chunked), a directory's tree id. */
  sha: string;
  /** A file's size; absent for a directory. */
  size?: number;
  /** A chunked file: its chunk list. */
  chunks?: string;
}

/** One point in a library's history. Key order is the encoding's: keep it. */
export interface Commit {
  v: number;
  tree: string;
  parent: string | null;
  device: string;
  device_name: string;
  time: number;
  message: string;
  enc: string;
  format: number;
  app: string;
}

export interface Chunks { size: number; sha: string; chunks: string[] }

const enc = new TextEncoder();
const dec = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });

export async function objectSha(kind: Kind, bytes: Uint8Array): Promise<string> {
  const head = enc.encode(`${kind} ${bytes.length}\0`);
  const all = new Uint8Array(head.length + bytes.length);
  all.set(head);
  all.set(bytes, head.length);
  const d = new Uint8Array(await crypto.subtle.digest("SHA-1", all));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export const isSha = (s: unknown): s is string => typeof s === "string" && /^[0-9a-f]{40}$/.test(s);
export const validName = (n: unknown): n is string => typeof n === "string" && n !== "" && n !== "." && n !== ".." && !/[\/\0]/.test(n);

/** Bytewise order of the names' UTF-8, as Rust sorts them. */
export function compareNames(a: string, b: string): number {
  const x = enc.encode(a), y = enc.encode(b);
  for (let i = 0; i < Math.min(x.length, y.length); i++) if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}

export function encodeTree(items: Item[]): Uint8Array {
  const sorted = [...items].sort((a, b) => compareNames(a.name, b.name));
  return enc.encode(JSON.stringify(sorted.map((i) => {
    const o: Item = { name: i.name, kind: i.kind, sha: i.sha };
    if (i.size !== undefined) o.size = i.size;
    if (i.chunks !== undefined) o.chunks = i.chunks;
    return o;
  })));
}

export class BadObject extends Error {}

export function decodeTree(bytes: Uint8Array): Item[] {
  let items: unknown;
  try { items = JSON.parse(dec.decode(bytes)); } catch { throw new BadObject("tree isn't JSON"); }
  if (!Array.isArray(items)) throw new BadObject("tree isn't a list");
  let last: string | null = null;
  for (const it of items as Item[]) {
    const file = it?.kind === "file";
    const ok = it && typeof it === "object" && validName(it.name) && (file || it.kind === "dir") && isSha(it.sha)
      && (it.chunks === undefined || (file && isSha(it.chunks)))
      && (file ? Number.isSafeInteger(it.size) && it.size! >= 0 : it.size === undefined)
      && (last === null || compareNames(last, it.name) < 0);
    if (!ok) throw new BadObject(`bad tree item ${JSON.stringify(it?.name)}`);
    last = it.name;
  }
  return items as Item[];
}

export function encodeCommit(c: Commit): Uint8Array {
  const { v, tree, parent, device, device_name, time, message, enc: e, format, app } = c;
  return enc.encode(JSON.stringify({ v, tree, parent, device, device_name, time, message, enc: e, format, app }));
}

export function decodeCommit(bytes: Uint8Array): Commit {
  let c: Commit;
  try { c = JSON.parse(dec.decode(bytes)); } catch { throw new BadObject("commit isn't JSON"); }
  const ok = c && Number.isSafeInteger(c.v) && isSha(c.tree) && (c.parent === null || isSha(c.parent))
    && typeof c.device === "string" && typeof c.device_name === "string" && Number.isSafeInteger(c.time)
    && typeof c.message === "string" && typeof c.enc === "string" && Number.isSafeInteger(c.format) && typeof c.app === "string";
  if (!ok) throw new BadObject("bad commit");
  return c;
}

export function encodeChunks(c: Chunks): Uint8Array {
  return enc.encode(JSON.stringify({ size: c.size, sha: c.sha, chunks: c.chunks }));
}

export function decodeChunks(bytes: Uint8Array): Chunks {
  let c: Chunks;
  try { c = JSON.parse(dec.decode(bytes)); } catch { throw new BadObject("chunk list isn't JSON"); }
  if (!c || !Number.isSafeInteger(c.size) || !isSha(c.sha) || !Array.isArray(c.chunks) || !c.chunks.every(isSha)) throw new BadObject("bad chunk list");
  return c;
}

/** The object that holds an item's contents. */
export function stored(it: Item): [string, Kind] {
  if (it.chunks) return [it.chunks, "chunks"];
  return [it.sha, it.kind === "file" ? "blob" : "tree"];
}

/**
 * The objects tree `next` needs that `prev` didn't have: what must be
 * stored before a head may move to a commit of it. Reads only directories
 * whose ids differ, so the work is bounded by the change.
 */
export async function introduced(next: string, prev: string | null, fetch: (sha: string) => Promise<Item[]>, out: [string, Kind][] = []): Promise<[string, Kind][]> {
  if (next === prev) return out;
  out.push([next, "tree"]);
  const old = new Map((prev ? await fetch(prev) : []).map((i) => [i.name, i]));
  for (const it of await fetch(next)) {
    const b = old.get(it.name);
    if (b && b.kind === it.kind && b.sha === it.sha && b.size === it.size && b.chunks === it.chunks) continue;
    if (it.kind === "dir") await introduced(it.sha, b?.kind === "dir" ? b.sha : null, fetch, out);
    else out.push(stored(it));
  }
  return out;
}

/** The files that differ between two trees, as [path, before, after]. */
export async function diff(a: string | null, b: string | null, fetch: (sha: string) => Promise<Item[]>, prefix = "", out: [string, Item | null, Item | null][] = []) {
  if (a === b) return out;
  const la = new Map((a ? await fetch(a) : []).map((i) => [i.name, i]));
  const lb = new Map((b ? await fetch(b) : []).map((i) => [i.name, i]));
  const names = [...new Set([...la.keys(), ...lb.keys()])].sort(compareNames);
  for (const n of names) {
    const x = la.get(n) ?? null, y = lb.get(n) ?? null;
    if (x?.sha === y?.sha && x?.kind === y?.kind) continue;
    const path = prefix ? `${prefix}/${n}` : n;
    await diff(x?.kind === "dir" ? x.sha : null, y?.kind === "dir" ? y.sha : null, fetch, path, out);
    const fx = x?.kind === "file" ? x : null, fy = y?.kind === "file" ? y : null;
    if (fx || fy) out.push([path, fx, fy]);
  }
  return out;
}

export const OBJECT_VERSION: number = protocol.object_version;

// ---- Encrypted libraries (docs/design/cloud-e2ee.md §3.2, §7) ----
// An encrypted object is an envelope: "QX1\0" ‖ kind ‖ epoch ‖ nrefs ‖ refs ‖ nonce ‖ ciphertext, as
// crates/core/src/remote/cloud/e2ee/keys.rs writes it. The service reads only the kind, the epoch
// and the refs (the ids it names: what completeness checks and garbage collection follow); its id
// is keyed, so it can't be checked here. test/e2ee.test.ts reads the Rust side's vectors.

const MAGIC = [0x51, 0x58, 0x31, 0x00];
const KIND_BYTES: Record<number, Kind> = { 1: "blob", 2: "tree", 3: "commit", 4: "chunks" };
export const ID_BYTES = 20;

export interface Envelope { kind: Kind; epoch: number; refs: string[] }

export const isSealed = (b: Uint8Array): boolean => b.length >= 4 && MAGIC.every((m, i) => b[i] === m);

export function parseEnvelope(b: Uint8Array): Envelope {
  if (b.length < 11 || !isSealed(b)) throw new BadObject("not an encrypted object");
  const kind = KIND_BYTES[b[4]];
  if (!kind) throw new BadObject("an encrypted object of an unknown kind");
  const epoch = ((b[5] << 24) | (b[6] << 16) | (b[7] << 8) | b[8]) >>> 0;
  const n = (b[9] << 8) | b[10];
  const body = 11 + n * ID_BYTES;
  if (b.length < body + 24 + 16) throw new BadObject("an encrypted object cut short");
  const refs: string[] = [];
  for (let i = 0; i < n; i++) refs.push([...b.subarray(11 + i * ID_BYTES, 11 + (i + 1) * ID_BYTES)].map((x) => x.toString(16).padStart(2, "0")).join(""));
  return { kind, epoch, refs };
}

/**
 * Whether `bytes` may be stored as object `sha` of `kind`: a plain object's id is checked; an
 * encrypted one's id is keyed (only the devices can check it), so its header must name the kind
 * and parse, and `sealed` must be allowed (the service's E2EE flag).
 */
export async function acceptable(kind: Kind, sha: string, bytes: Uint8Array, sealed: boolean): Promise<boolean> {
  if (sealed && isSealed(bytes)) { try { return parseEnvelope(bytes).kind === kind; } catch { return false; } }
  return (await objectSha(kind, bytes)) === sha;
}

/**
 * The objects commit `next` reaches that commit `prev` doesn't, found without reading any names:
 * level by level, what is new on one side is compared with what is gone on the other, so the work
 * follows the change, as `introduced` does by name (a subtree moved to another depth is walked
 * whole: more work, never a wrong answer). `refs` gives a stored node's refs, `[]` for a leaf,
 * null when it isn't stored (listed in `missing`, not followed).
 */
export async function introducedRefs(next: string, prev: string | null, refs: (sha: string) => Promise<string[] | null>): Promise<{ added: string[]; missing: string[] }> {
  const added: string[] = [], missing: string[] = [];
  const seen = new Set<string>();
  let fresh = [next], gone = prev ? [prev] : [];
  while (fresh.length) {
    // What both sides have at this level is the same subtree: neither is followed.
    const f = new Set(fresh), g = new Set(gone);
    const nf = fresh.filter((s) => !g.has(s) && !seen.has(s)), ng = gone.filter((s) => !f.has(s));
    const nextFresh: string[] = [], nextGone: string[] = [];
    for (const s of nf) {
      seen.add(s);
      added.push(s);
      const r = await refs(s);
      if (r === null) missing.push(s); else nextFresh.push(...r);
    }
    for (const s of ng) { const r = await refs(s); if (r) nextGone.push(...r); }
    fresh = [...new Set(nextFresh)];
    gone = [...new Set(nextGone)];
  }
  return { added, missing };
}
