// End-to-end encrypted libraries (docs/design/cloud-e2ee.md §7, §12): an encrypted library as the
// Rust client writes it (shared/e2ee-library.json, made by fdl_core's
// `encrypted_vectors_open_and_hold_no_plaintext`) goes up through the API, moves the head, comes
// back through `/changes`, survives garbage collection; then everything the service keeps (R2,
// the account's and the library's SQLite, D1) is searched for the plaintext it must not hold.
import { describe, expect, it } from "vitest";
import { P, decodeFramed, encodeBatch, encodeFramed, type Changes } from "../shared/api";

const encodeBatchOf = (o: [string, Kind, Uint8Array][]) => encodeBatch(o);
import { acceptable, introducedRefs, objectSha, parseEnvelope, type Kind } from "../shared/objects";
import vectors from "../shared/e2ee-library.json";
import { DAY, E, accountStub, call, commit, age, drain, eventually, gcDone, inDO, libraryStub, move, newLibrary, signIn, userOf } from "./helpers";

const V2 = { [P.headers.protocol]: String(P.protocol) };
const call2 = (t: string, method: string, path: string, body?: unknown) => call(t, method, path, body, V2);

async function sealedLibrary(t: string): Promise<string> {
  const r = await call2(t, "POST", "/v1/libraries", { name: "ignored", format: 6, enc: "x1", meta: "c2VhbGVkIG1ldGE=", keys: [{ epoch: 1, box: "d3JhcHBlZA==" }] });
  expect(r.status).toBe(201);
  const l = (await r.json()) as any;
  expect(l).toMatchObject({ name: "", enc: "x1", meta: "c2VhbGVkIG1ldGE=" });
  return l.id;
}

type Obj = [string, Kind, Uint8Array];
const objs = (c: (typeof vectors.commits)[number]): Obj[] => c.objects.map(([s, k, b]) => [s, k as Kind, Uint8Array.from(atob(b), (x) => x.charCodeAt(0))]);

async function push(t: string, lib: string, expect_: string | null, commit: string, objects: Obj[]) {
  return call2(t, "POST", `/v1/libraries/${lib}/commit`, encodeFramed({ expect: expect_, commit }, objects));
}

/** Every byte the service keeps for `user` and `lib`, as one run. */
async function everything(user: string, lib: string): Promise<Uint8Array> {
  const parts: Uint8Array[] = [];
  const enc = new TextEncoder();
  const dump = (s: DurableObjectState) => {
    for (const t of s.storage.sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '_cf_%'").toArray()) {
      for (const r of s.storage.sql.exec(`SELECT * FROM "${t.name}"`).toArray())
        for (const v of Object.values(r)) parts.push(v instanceof ArrayBuffer ? new Uint8Array(v) : enc.encode(String(v)));
    }
  };
  await inDO(accountStub(user), (_o, s) => dump(s));
  await inDO(libraryStub(lib), (_o, s) => dump(s));
  for (const o of (await E.OBJECTS.list({ prefix: `u/${user}/` })).objects) parts.push(new Uint8Array(await (await E.OBJECTS.get(o.key)).arrayBuffer()));
  for (const t of ["users", "libraries", "sessions"]) {
    for (const r of (await E.DB.prepare(`SELECT * FROM ${t}`).all()).results) for (const v of Object.values(r)) parts.push(v instanceof ArrayBuffer ? new Uint8Array(v) : enc.encode(String(v)));
  }
  const n = parts.reduce((a, p) => a + p.length + 1, 0), out = new Uint8Array(n);
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length + 1; }
  return out;
}

const contains = (hay: Uint8Array, needle: Uint8Array) => {
  outer: for (let i = 0; i + needle.length <= hay.length; i++) {
    for (let j = 0; j < needle.length; j++) if (hay[i + j] !== needle[j]) continue outer;
    return true;
  }
  return false;
};

describe("encrypted libraries", () => {
  it("reads only the envelope: kind, epoch and refs", async () => {
    const [c1] = vectors.commits;
    for (const [sha, kind, b] of objs(c1)) {
      const e = parseEnvelope(b);
      expect(e.kind).toBe(kind);
      expect(e.epoch).toBe(vectors.epoch);
      expect(await acceptable(kind, sha, b, true)).toBe(true);
      // With the flag off, or as another kind, it's refused.
      expect(await acceptable(kind, sha, b, false)).toBe(false);
      expect(await acceptable(kind === "blob" ? "tree" : "blob", sha, b, true)).toBe(false);
    }
    const commit = objs(c1).find(([, k]) => k === "commit")!;
    expect(parseEnvelope(commit[2]).refs).toHaveLength(1);   // its tree
    // A changed header doesn't parse into something else silently.
    const cut = commit[2].slice(0, 20);
    expect(() => parseEnvelope(cut)).toThrow();
  });

  it("syncs through the API, and the service keeps no plaintext", async () => {
    const t = await signIn("e2ee@example.com");
    const user = await userOf(t);
    const lib = await sealedLibrary(t);
    const [c1, c2] = vectors.commits;
    // An older app (protocol 1) is asked to update; it can still see the library is there.
    expect((await call(t, "POST", `/v1/libraries/${lib}/changes`, { from: null })).status).toBe(426);
    // So is 0.2.6 and before (protocol 2 without end-to-end encryption): told to update, nothing sealed handed over.
    for (const app of ["0.2.6/macos", "0.2.2/windows", "", "nonsense"]) {
      const r = await call(t, "POST", `/v1/libraries/${lib}/changes`, { from: null }, { [P.headers.protocol]: "2", [P.headers.app]: app });
      expect(r.status, app).toBe(426);
    }
    // 0.2.7 (protocol 2) and later have it.
    for (const app of ["0.2.7/macos", "0.2.10/ios", "1.0.0/cli"]) {
      expect((await call(t, "POST", `/v1/libraries/${lib}/changes`, { from: null }, { [P.headers.protocol]: "2", [P.headers.app]: app })).status, app).toBe(200);
    }
    expect((await call(t, "GET", `/v1/libraries/${lib}`)).status).toBe(200);
    // A plaintext commit isn't taken into it.
    const plain = await commit(t, { "a.md": "plaintext" }, null);
    let r0 = await call2(t, "POST", `/v1/libraries/${lib}/head`, { expect: null, commit: plain });
    expect(r0.status).toBe(400);

    // Incomplete: the commit and its tree without the blobs.
    let r = await push(t, lib, null, c1.commit, objs(c1).filter(([, k]) => k !== "blob"));
    expect(r.status).toBe(409);
    expect(((await r.json()) as any).error.code).toBe("missing_objects");
    r = await push(t, lib, null, c1.commit, objs(c1));
    expect(r.status).toBe(200);
    expect(await r.json()).toEqual({ commit: c1.commit, seq: 1 });
    r = await push(t, lib, c1.commit, c2.commit, objs(c2));
    expect(r.status).toBe(200);
    // Nor an encrypted one into a plaintext library.
    const other = await newLibrary(t, "Plain");
    expect((await push(t, other, null, c1.commit, objs(c1))).status).toBe(400);
    // A stale parent: refused as before.
    expect((await push(t, lib, null, c2.commit, [])).status).toBe(409);

    // /changes: no file list (the device compares), the commit and the new trees, then small blobs.
    r = await call2(t, "POST", `/v1/libraries/${lib}/changes`, { from: c1.commit });
    const [answer, got] = decodeFramed<Changes>(new Uint8Array(await r.arrayBuffer()));
    expect(answer.changes).toBeNull();
    expect(answer.to).toBe(c2.commit);
    expect(got[0][0]).toBe(c2.commit);
    expect(new Set(got.map(([s]) => s))).toEqual(new Set(objs(c2).map(([s]) => s)));
    // From nothing: all of it.
    r = await call2(t, "POST", `/v1/libraries/${lib}/changes`, { from: null });
    const [, all] = decodeFramed<Changes>(new Uint8Array(await r.arrayBuffer()));
    const reach = await introducedRefs(c2.commit, null, async (s) => { const o = [...objs(c1), ...objs(c2)].find(([x]) => x === s); return o ? parseEnvelope(o[2]).refs : null; });
    expect(reach.missing).toEqual([]);
    expect(new Set(all.map(([s]) => s))).toEqual(new Set(reach.added));

    // The server can't restore an encrypted version: the device does.
    r = await call2(t, "POST", `/v1/libraries/${lib}/restore`, { commit: c1.commit, expect: c2.commit });
    expect(r.status).toBe(400);

    // Garbage collection keeps what the head reaches (c1's version of the file is history, kept).
    await age(user, 8 * DAY);
    await accountStub(user).scheduleGc(user, 0, true);
    await drain(user, gcDone);
    const missing = (await (await call(t, "POST", "/v1/objects/missing", { shas: [...objs(c1), ...objs(c2)].map(([s]) => s) })).json()) as any;
    expect(missing).toEqual({ missing: [] });

    // Everything the service holds: none of the names, contents or device names.
    const stored = await everything(user, lib);
    expect(stored.length).toBeGreaterThan(1000);
    const enc = new TextEncoder();
    for (const s of vectors.secrets) {
      const utf16 = new Uint8Array(new Uint16Array([...s].flatMap((ch) => { const c = ch.codePointAt(0)!; return c > 0xffff ? [0xd800 + ((c - 0x10000) >> 10), 0xdc00 + ((c - 0x10000) & 0x3ff)] : [c]; })).buffer);
      for (const form of [enc.encode(s), utf16, enc.encode(btoa(String.fromCharCode(...enc.encode(s))))]) expect(contains(stored, form), s).toBe(false);
    }
    // The control: what was said in the clear is found (the plaintext library's name).
    expect(contains(stored, enc.encode("Plain"))).toBe(true);
  });

  it("follows refs by level, the work bounded by the change", async () => {
    const graph: Record<string, string[]> = { c2: ["t2"], t2: ["d1", "d2b"], d2b: ["f3"], c1: ["t1"], t1: ["d1", "d2"], d2: ["f2"], d1: ["f1"], f1: [], f2: [], f3: [] };
    const read: string[] = [];
    const got = await introducedRefs("c2", "c1", async (s) => { read.push(s); return graph[s] ?? null; });
    expect(got.added.sort()).toEqual(["c2", "d2b", "f3", "t2"]);
    expect(read).not.toContain("d1");
    expect(read).not.toContain("f1");
    expect((await introducedRefs("c2", "c1", async (s) => (s === "f3" ? null : graph[s] ?? null))).missing).toEqual(["f3"]);
  });

  it("keeps the device list in order, the boxes and the library keys, and a pairing mailbox", async () => {
    const t = await signIn("keys@example.com");
    expect(await (await call2(t, "GET", "/v1/keys/log")).json()).toEqual({ records: [] });
    let r = await call2(t, "POST", "/v1/keys/log", { seq: 1, body: "genesis" });
    expect(await r.json()).toEqual({ records: [{ seq: 1, body: "genesis" }] });
    // Only right after the last: a device behind is told where the list is.
    r = await call2(t, "POST", "/v1/keys/log", { seq: 1, body: "fork" });
    expect(r.status).toBe(409);
    expect(await r.json()).toMatchObject({ error: { code: "head_moved", head: { seq: 1 } } });
    expect((await call2(t, "POST", "/v1/keys/log", { seq: 3, body: "gap" })).status).toBe(409);
    await call2(t, "POST", "/v1/keys/log", { seq: 2, body: "add device" });
    expect(await (await call2(t, "GET", "/v1/keys/log?after=1")).json()).toEqual({ records: [{ seq: 2, body: "add device" }] });
    // Another account sees none of it.
    const u = await signIn("other-keys@example.com");
    expect(await (await call2(u, "GET", "/v1/keys/log")).json()).toEqual({ records: [] });

    const fp = (c: string) => c.repeat(32);
    r = await call2(t, "PUT", "/v1/keys/boxes", { boxes: [{ epoch: 1, recipient: fp("a"), box: "A" }, { epoch: 1, recipient: fp("b"), box: "B" }] });
    expect(((await r.json()) as any).boxes).toHaveLength(2);
    r = await call2(t, "PUT", "/v1/keys/boxes", { boxes: [{ epoch: 2, recipient: fp("a"), box: "A2" }], remove: [{ epoch: 1, recipient: fp("b") }] });
    expect(await r.json()).toEqual({ boxes: [{ epoch: 1, recipient: fp("a"), box: "A" }, { epoch: 2, recipient: fp("a"), box: "A2" }] });
    expect((await call2(t, "PUT", "/v1/keys/boxes", { boxes: [{ epoch: 1, recipient: "not hex", box: "x" }] })).status).toBe(400);
    expect(await (await call2(u, "GET", "/v1/keys/boxes")).json()).toEqual({ boxes: [] });

    const lib = await sealedLibrary(t);
    r = await call2(t, "PUT", `/v1/libraries/${lib}/keys`, { keys: [{ epoch: 1, box: "changed" }, { epoch: 2, box: "K2" }] });
    // An epoch's key never changes.
    expect(await r.json()).toEqual({ keys: [{ epoch: 1, box: "d3JhcHBlZA==" }, { epoch: 2, box: "K2" }] });
    expect((await call2(u, "GET", `/v1/libraries/${lib}/keys`)).status).toBe(404);
    r = await call2(t, "PATCH", `/v1/libraries/${lib}`, { meta: "bmV3IG1ldGE=" });
    expect(await r.json()).toMatchObject({ name: "", meta: "bmV3IG1ldGE=" });

    // Pairing: a mailbox between the session that opened it and one other, each in one role, gone when closed.
    const t2 = await signIn("keys@example.com"), t3 = await signIn("keys@example.com");
    const box = (await (await call2(t, "POST", "/v1/keys/pair")).json()) as any;
    expect(box.expires).toBeGreaterThan(Date.now());
    expect(await (await call2(t, "GET", "/v1/keys/pair")).json()).toEqual({ pairings: [box] });
    expect((await call2(t2, "PUT", `/v1/keys/pair/${box.id}`, { body: "hello" })).status).toBe(400);
    expect((await call2(t2, "PUT", `/v1/keys/pair/${box.id}`, { body: "n:commit:x" })).status).toBe(200);
    expect((await call2(t, "PUT", `/v1/keys/pair/${box.id}`, { body: "n:hello:y" })).status).toBe(403);
    expect((await call2(t, "PUT", `/v1/keys/pair/${box.id}`, { body: "h:key:z" })).status).toBe(200);
    // A third session of the same account (a stolen one) can't write in either role.
    expect((await call2(t3, "PUT", `/v1/keys/pair/${box.id}`, { body: "h:key:w" })).status).toBe(403);
    expect((await call2(t3, "PUT", `/v1/keys/pair/${box.id}`, { body: "n:reveal:w" })).status).toBe(403);
    expect((await call2(t2, "PUT", `/v1/keys/pair/${box.id}`, { body: "h:key:w" })).status).toBe(403);
    expect(await (await call2(t, "GET", `/v1/keys/pair/${box.id}?after=1`)).json()).toEqual({ messages: [{ n: 2, body: "h:key:z" }] });
    expect((await call2(u, "GET", `/v1/keys/pair/${box.id}`)).status).toBe(404);
    await call2(t3, "DELETE", `/v1/keys/pair/${box.id}`);
    expect((await call2(t, "GET", `/v1/keys/pair/${box.id}`)).status).toBe(200);
    await call2(t2, "DELETE", `/v1/keys/pair/${box.id}`);
    expect((await call2(t, "GET", `/v1/keys/pair/${box.id}`)).status).toBe(404);
    // A session's new pairing replaces its last: opening again and again never runs into the limit.
    let last: any;
    for (let i = 0; i < 8; i++) last = (await (await call2(t2, "POST", "/v1/keys/pair")).json()) as any;
    expect((await (await call2(t, "GET", "/v1/keys/pair")).json() as any).pairings).toEqual([last]);
  });

  it("encrypts a plaintext library and lets go of its plaintext", async () => {
    const t = await signIn("migrate@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "机密计划-文件名");
    const p1 = await commit(t, { "项目X-目录": { "机密计划-文件名.md": "绝密内容-alpha-7c1f" } }, null);
    await move(t, lib, null, p1);
    const p2 = await commit(t, { "项目X-目录": { "机密计划-文件名.md": "绝密内容-alpha-7c1f v2" } }, p1);
    await move(t, lib, p1, p2);
    const [c1, c2] = vectors.commits;
    for (const c of [c1, c2]) expect((await call2(t, "POST", "/v1/objects/upload", encodeBatchOf(objs(c)))).status).toBe(200);
    const body = { expect: p2, commits: [c1.commit, c2.commit], meta: "bWV0YQ==", keys: [{ epoch: 1, box: "Kw==" }] };
    // From a stale head: refused, nothing changed.
    let r = await call2(t, "POST", `/v1/libraries/${lib}/encrypt`, { ...body, expect: p1 });
    expect(r.status).toBe(409);
    r = await call2(t, "POST", `/v1/libraries/${lib}/encrypt`, body);
    expect(r.status).toBe(200);
    expect(await r.json()).toEqual({ commit: c2.commit, seq: 4 });
    let l = (await (await call2(t, "GET", `/v1/libraries/${lib}`)).json()) as any;
    expect(l).toMatchObject({ name: "", enc: "x1", meta: "bWV0YQ==", head: c2.commit });
    // D1's plaintext version rows go after the answer; the time they went is set then.
    for (let i = 0; i < 50 && !l.plaintext_purged; i++) { await new Promise((r) => setTimeout(r, 20)); l = (await (await call2(t, "GET", `/v1/libraries/${lib}`)).json()) as any; }
    expect(l.plaintext_purged).toBeGreaterThan(0);
    expect((await E.DB.prepare("SELECT COUNT(*) AS n FROM file_versions WHERE library_id = ?").bind(lib).first<{ n: number }>())!.n).toBe(0);
    expect(await inDO(libraryStub(lib), (o) => o.sql.exec("SELECT COUNT(*) AS n FROM file_versions").one().n)).toBe(0);
    const log = (await (await call2(t, "GET", `/v1/libraries/${lib}/log`)).json()) as any;
    expect(log.commits.map((c: any) => c.commit)).toEqual([c2.commit, c1.commit]);
    // Once is enough.
    expect((await call2(t, "POST", `/v1/libraries/${lib}/encrypt`, { ...body, expect: c2.commit })).status).toBe(400);
    // The collection lets go of the plaintext, released (no week's grace).
    await age(user, 20 * 60_000);
    await drain(user, gcDone);
    const missing = ((await (await call2(t, "POST", "/v1/objects/missing", { shas: [p1, p2] })).json()) as any).missing;
    expect(missing.sort()).toEqual([p1, p2].sort());
    const stored = await everything(user, lib);
    const enc = new TextEncoder();
    for (const s of vectors.secrets) expect(contains(stored, enc.encode(s)), s).toBe(false);
  });

  it("lets a folder being encrypted go past the space while both copies are up, and shows the copy apart from history", async () => {
    const t = await signIn("migrate-full@example.com");
    const user = await userOf(t);
    const lib = await newLibrary(t, "大文件夹");
    const p1 = await commit(t, { "图片.png": "p".repeat(100_000) }, null);
    await move(t, lib, null, p1);
    await eventually(() => E.DB.prepare("SELECT bytes FROM libraries WHERE id = ?").bind(lib).first(), (r: any) => r?.bytes > 0);
    await inDO(accountStub(user), (o) => o.setQuota(o.used()));
    // The encrypted copy of the picture (a big blob, to R2) and a tree (kept in the account).
    const big = new Uint8Array(100_051).fill(7), small = new Uint8Array(500).fill(9);
    const put = async (b: Uint8Array) => call(t, "PUT", `/v1/objects/${await objectSha("blob", b)}`, b, { ...V2, [P.headers.object]: "blob" });
    // Full, and no folder being encrypted: refused.
    expect((await put(big)).status).toBe(413);
    // Its key made (the migration begun): room for its plaintext's size past the quota.
    await E.DB.prepare("INSERT INTO library_keys (library_id, epoch, box, created_at) VALUES (?, 1, 'Kw==', ?)").bind(lib, Date.now()).run();
    expect((await put(big)).status).toBe(200);
    expect((await put(small)).status).toBe(200);
    // Not twice the folder: a second copy's worth is refused.
    expect((await put(new Uint8Array(200_000).fill(3))).status).toBe(413);
    // A key made over a week ago (a migration left for good): no room.
    await E.DB.prepare("UPDATE library_keys SET created_at = ? WHERE library_id = ?").bind(Date.now() - 8 * DAY, lib).run();
    expect((await put(new Uint8Array(2000).fill(4))).status).toBe(413);
    // Still under way: after a collection, the copy no commit reaches yet is history's `pending`, not older versions.
    await E.DB.prepare("UPDATE library_keys SET created_at = ? WHERE library_id = ?").bind(Date.now(), lib).run();
    await age(user, 20 * 60_000);
    await drain(user, gcDone);
    const u = ((await (await call2(t, "GET", "/v1/me")).json()) as any).usage;
    expect(u.pending).toBe(100_051 + 500);
    expect(u.history).toBeGreaterThanOrEqual(u.pending);
    // Left for good, the space full of it: nothing can go up and nothing will use it, so it goes (not in a week).
    await E.DB.prepare("UPDATE library_keys SET created_at = ? WHERE library_id = ?").bind(Date.now() - 8 * DAY, lib).run();
    // A refusal brings a collection forward, at most hourly (the last was a moment ago).
    await inDO(accountStub(user), (o) => o.set("refused_at", Date.now() - 3_600_001));
    expect((await put(new Uint8Array(2000).fill(5))).status).toBe(413);
    await drain(user, gcDone);
    const after = ((await (await call2(t, "GET", "/v1/me")).json()) as any).usage;
    expect(after.pending).toBe(0);
    expect(((await (await call2(t, "POST", "/v1/objects/missing", { shas: [await objectSha("blob", big)] })).json()) as any).missing).toHaveLength(1);
    // The plaintext, in the folder's commit, stays.
    expect(((await (await call2(t, "POST", "/v1/objects/missing", { shas: [p1] })).json()) as any).missing).toHaveLength(0);
  });

  it("encrypts an empty plaintext library with no history", async () => {
    const t = await signIn("empty@example.com");
    const lib = await newLibrary(t, "空的");
    const body = { expect: null, commits: [], meta: "bWV0YQ==", keys: [{ epoch: 1, box: "Kw==" }] };
    const r = await call2(t, "POST", `/v1/libraries/${lib}/encrypt`, body);
    expect(r.status).toBe(200);
    expect(await r.json()).toEqual({ commit: null, seq: 0 });
    expect((await (await call2(t, "GET", `/v1/libraries/${lib}`)).json()) as any).toMatchObject({ name: "", enc: "x1" });
    // A library with something in it needs its history.
    const other = await newLibrary(t, "有的");
    const p1 = await commit(t, { "a.md": "x" }, null);
    await move(t, other, null, p1);
    expect((await call2(t, "POST", `/v1/libraries/${other}/encrypt`, { ...body, expect: p1 })).status).toBe(400);
  });
});
