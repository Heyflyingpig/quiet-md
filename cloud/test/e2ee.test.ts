// End-to-end encrypted libraries (docs/design/cloud-e2ee.md §7, §12): an encrypted library as the
// Rust client writes it (shared/e2ee-library.json, made by fdl_core's
// `encrypted_vectors_open_and_hold_no_plaintext`) goes up through the API, moves the head, comes
// back through `/changes`, survives garbage collection; then everything the service keeps (R2,
// the account's and the library's SQLite, D1) is searched for the plaintext it must not hold.
import { describe, expect, it } from "vitest";
import { P, decodeFramed, encodeFramed, type Changes } from "../shared/api";
import { acceptable, introducedRefs, parseEnvelope, type Kind } from "../shared/objects";
import vectors from "../shared/e2ee-library.json";
import { DAY, E, accountStub, call, drain, gcDone, inDO, libraryStub, newLibrary, signIn, userOf } from "./helpers";

type Obj = [string, Kind, Uint8Array];
const objs = (c: (typeof vectors.commits)[number]): Obj[] => c.objects.map(([s, k, b]) => [s, k as Kind, Uint8Array.from(atob(b), (x) => x.charCodeAt(0))]);

async function push(t: string, lib: string, expect_: string | null, commit: string, objects: Obj[]) {
  return call(t, "POST", `/v1/libraries/${lib}/commit`, encodeFramed({ expect: expect_, commit }, objects));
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
    const lib = await newLibrary(t, "Notes");
    const [c1, c2] = vectors.commits;
    // Incomplete: the commit and its tree without the blobs.
    let r = await push(t, lib, null, c1.commit, objs(c1).filter(([, k]) => k !== "blob"));
    expect(r.status).toBe(409);
    expect(((await r.json()) as any).error.code).toBe("missing_objects");
    r = await push(t, lib, null, c1.commit, objs(c1));
    expect(r.status).toBe(200);
    expect(await r.json()).toEqual({ commit: c1.commit, seq: 1 });
    r = await push(t, lib, c1.commit, c2.commit, objs(c2));
    expect(r.status).toBe(200);
    // A stale parent: refused as before.
    expect((await push(t, lib, null, c2.commit, [])).status).toBe(409);

    // /changes: no file list (the device compares), the commit and the new trees, then small blobs.
    r = await call(t, "POST", `/v1/libraries/${lib}/changes`, { from: c1.commit });
    const [answer, got] = decodeFramed<Changes>(new Uint8Array(await r.arrayBuffer()));
    expect(answer.changes).toBeNull();
    expect(answer.to).toBe(c2.commit);
    expect(got[0][0]).toBe(c2.commit);
    expect(new Set(got.map(([s]) => s))).toEqual(new Set(objs(c2).map(([s]) => s)));
    // From nothing: all of it.
    r = await call(t, "POST", `/v1/libraries/${lib}/changes`, { from: null });
    const [, all] = decodeFramed<Changes>(new Uint8Array(await r.arrayBuffer()));
    const reach = await introducedRefs(c2.commit, null, async (s) => { const o = [...objs(c1), ...objs(c2)].find(([x]) => x === s); return o ? parseEnvelope(o[2]).refs : null; });
    expect(reach.missing).toEqual([]);
    expect(new Set(all.map(([s]) => s))).toEqual(new Set(reach.added));

    // The server can't restore an encrypted version: the device does.
    r = await call(t, "POST", `/v1/libraries/${lib}/restore`, { commit: c1.commit, expect: c2.commit });
    expect(r.status).toBe(400);

    // Garbage collection keeps what the head reaches (c1's version of the file is history, kept).
    await inDO(accountStub(user), (o) => o.sql.exec("UPDATE objects SET created = created - ?", 8 * DAY));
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
    // The control: the library's own name is kept (encrypted with the account's key from E3 on, §7).
    expect(contains(stored, enc.encode("Notes"))).toBe(true);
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
});
