// Shared by the end-to-end tests: calling the API as a device, making
// commits, and driving an account's alarm jobs to the end.
import { SELF, env, runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { expect } from "vitest";
import * as zlib from "node:zlib";
import { P, type Library, type SignedIn } from "../shared/api";
import { encodeChunks, encodeCommit, encodeTree, objectSha, type Item, type Kind } from "../shared/objects";
import type { Account } from "../api/src/account";
import type { Library as LibraryDO } from "../api/src/library";

export const enc = new TextEncoder();
export const BASE = "https://api.test";
export const E = env as any;
export const DAY = 86_400_000;

export async function call(token: string | null, method: string, path: string, body?: unknown, headers: Record<string, string> = {}) {
  const h: Record<string, string> = { [P.headers.protocol]: "1", ...headers };
  if (token) h.Authorization = `Bearer ${token}`;
  const b = body instanceof Uint8Array ? body : body === undefined ? undefined : JSON.stringify(body);
  return SELF.fetch(`${BASE}${path}`, { method, headers: h, body: b });
}

export async function signIn(email: string): Promise<string> {
  const r = await call(null, "POST", "/v1/auth/google", { id_token: `dev:${email}`, device_id: `dev-${email}`, device_name: "Mac", platform: "macos" });
  expect(r.status).toBe(200);
  return ((await r.json()) as SignedIn).token;
}

export async function userOf(token: string): Promise<string> {
  return ((await (await call(token, "GET", "/v1/me")).json()) as any).user.id;
}

export async function put(token: string, kind: Kind, bytes: Uint8Array) {
  const sha = await objectSha(kind, bytes);
  const r = await call(token, "PUT", `/v1/objects/${sha}`, bytes, { [P.headers.object]: kind });
  expect(r.status).toBe(200);
  return sha;
}

/** A tree of nested `files` (a string is a file, an object a directory, a Uint8Array a chunked file), uploaded. */
export type Files = { [name: string]: string | Uint8Array | Files };

export async function tree(token: string, files: Files): Promise<string> {
  const items: Item[] = [];
  for (const [name, v] of Object.entries(files)) {
    if (typeof v === "string") {
      const b = enc.encode(v);
      items.push({ name, kind: "file", sha: await put(token, "blob", b), size: b.length });
    } else if (v instanceof Uint8Array) {
      const chunks: string[] = [];
      for (let at = 0; at < v.length; at += P.chunk_size) chunks.push(await put(token, "blob", v.subarray(at, at + P.chunk_size)));
      const list = await put(token, "chunks", encodeChunks({ size: v.length, sha: await objectSha("blob", v), chunks }));
      items.push({ name, kind: "file", sha: await objectSha("blob", v), size: v.length, chunks: list });
    } else items.push({ name, kind: "dir", sha: await tree(token, v) });
  }
  return put(token, "tree", encodeTree(items));
}

export async function commit(token: string, files: Files, parent: string | null, time = 1764000000000) {
  const t = await tree(token, files);
  return put(token, "commit", encodeCommit({ v: 1, tree: t, parent, device: "d", device_name: "Mac", time, message: "m", enc: "none", format: 6, app: "test" }));
}

export async function newLibrary(token: string, name = "Quiet.md"): Promise<string> {
  const r = await call(token, "POST", "/v1/libraries", { name, format: 6 });
  expect(r.status).toBe(201);
  return ((await r.json()) as Library).id;
}

export async function move(token: string, lib: string, expect_: string | null, c: string) {
  const r = await call(token, "POST", `/v1/libraries/${lib}/head`, { expect: expect_, commit: c });
  expect(r.status).toBe(200);
  return r.json() as Promise<{ commit: string; seq: number }>;
}

export const accountStub = (user: string) => E.ACCOUNT.get(E.ACCOUNT.idFromName(user)) as DurableObjectStub<Account>;
export const libraryStub = (id: string) => E.LIBRARY.get(E.LIBRARY.idFromName(id)) as DurableObjectStub<LibraryDO>;

export const inDO = runInDurableObject as unknown as <T>(stub: unknown, f: (o: any, state: DurableObjectState) => T | Promise<T>) => Promise<T>;

/** Runs the account's alarm until `done` says so. */
export async function drain(user: string, done: (jobs: { name: string; due: number; state: any }[]) => boolean, max = 2000) {
  const stub = accountStub(user);
  for (let i = 0; i < max; i++) {
    const jobs = await stub.jobs();
    if (done(jobs)) return;
    await runDurableObjectAlarm(stub as any);
  }
  throw new Error(`jobs didn't finish: ${JSON.stringify(await stub.jobs())}`);
}

/** Makes the account's objects `ms` older, as if that time had passed, and a collection waiting on time
 *  (the daily one, or released objects too young to take, `release_due`) due at once. Its own alarm may
 *  already have run one meanwhile (due at once after a release or a drop), which found them too young
 *  and cleared the account's `dirty`: as the time passing would, a full one runs (weekly, past GRACE). */
export async function age(user: string, ms: number) {
  // One under way finishes first: it may be past the point where it would have taken them.
  const stub = accountStub(user);
  for (let i = 0; i < 2000; i++) {
    const gc = (await stub.jobs()).find((j) => j.name === "gc");
    if (!gc || gc.state.phase === "start") break;
    await runDurableObjectAlarm(stub as any);
  }
  await inDO(stub, (o: any) => {
    o.sql.exec("UPDATE objects SET created = created - ?", ms);
    if (o.get("release_due") !== null) o.set("release_due", Date.now() - 1);
    // A run that found them too young cleared `dirty`; the next would skip until the weekly full one.
    o.set("dirty", 1);
    o.sql.exec("UPDATE jobs SET due = ? WHERE name = 'gc' AND json_extract(state, '$.phase') = 'start'", Date.now());
  });
}

export const noJob = (name: string) => (jobs: { name: string }[]) => !jobs.some((j) => j.name === name);
/** The daily collection has run and is booked for tomorrow again. */
export const gcDone = (jobs: { name: string; due: number; state: any }[]) => {
  const j = jobs.find((x) => x.name === "gc");
  return !!j && j.state.phase === "start" && j.due > Date.now() + 3_600_000;
};

/** Waits for something the API does after answering (ctx.waitUntil). */
export async function eventually<T>(f: () => Promise<T>, ok: (v: T) => boolean, tries = 50): Promise<T> {
  let v = await f();
  for (let i = 0; i < tries && !ok(v); i++) { await new Promise((r) => setTimeout(r, 20)); v = await f(); }
  return v;
}

/** Reads a zip, checking every entry's CRC, local header and data descriptor against the central directory. */
export function readZip(b: Uint8Array): Map<string, Uint8Array> {
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength), dec = new TextDecoder();
  let e = b.length - 22;
  while (e >= 0 && v.getUint32(e, true) !== 0x06054b50) e--;
  expect(e).toBeGreaterThanOrEqual(0);
  const count = v.getUint16(e + 10, true), cdOff = v.getUint32(e + 16, true);
  const out = new Map<string, Uint8Array>();
  let p = cdOff;
  for (let i = 0; i < count; i++) {
    expect(v.getUint32(p, true)).toBe(0x02014b50);
    const crc = v.getUint32(p + 16, true), size = v.getUint32(p + 24, true);
    const nl = v.getUint16(p + 28, true), xl = v.getUint16(p + 30, true), cl = v.getUint16(p + 32, true), off = v.getUint32(p + 42, true);
    expect(v.getUint16(p + 8, true) & 0x0808).toBe(0x0808);
    const name = dec.decode(b.subarray(p + 46, p + 46 + nl));
    p += 46 + nl + xl + cl;
    expect(v.getUint32(off, true)).toBe(0x04034b50);
    const ln = v.getUint16(off + 26, true), lx = v.getUint16(off + 28, true);
    expect(dec.decode(b.subarray(off + 30, off + 30 + ln))).toBe(name);
    const at = off + 30 + ln + lx, data = b.subarray(at, at + size);
    expect(zlib.crc32(data) >>> 0).toBe(crc);
    expect(v.getUint32(at + size, true)).toBe(0x08074b50);
    expect(v.getUint32(at + size + 4, true)).toBe(crc);
    expect(v.getUint32(at + size + 8, true)).toBe(size);
    out.set(name, data);
  }
  return out;
}
