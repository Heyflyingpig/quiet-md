// A push and a pull in one request each (docs/design/cloud-sync.md §3):
// `/commit` stores the objects and moves the head; `/changes` lists what
// changed between two commits with the small new contents inline.
import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { P, decodeFramed, encodeFramed, type Changes, type Fed, type Head, type Push, type SignedIn } from "../shared/api";
import { encodeChunks, encodeCommit, encodeTree, objectSha, type Item, type Kind } from "../shared/objects";
import { E, accountStub, call, commit, enc, eventually, inDO, move, newLibrary, put, signIn, userOf } from "./helpers";

type Obj = [string, Kind, Uint8Array];
const obj = async (kind: Kind, b: Uint8Array): Promise<Obj> => [await objectSha(kind, b), kind, b];

/** A commit of top-level `files` on `parent`, as the objects a device would send (nothing uploaded). */
async function made(files: Record<string, string | Uint8Array>, parent: string | null): Promise<{ sha: string; objs: Obj[] }> {
  const objs: Obj[] = [], items: Item[] = [];
  for (const [name, v] of Object.entries(files)) {
    const b = typeof v === "string" ? enc.encode(v) : v;
    if (b.length > P.chunk_size) {
      const chunks: string[] = [];
      for (let at = 0; at < b.length; at += P.chunk_size) { const o = await obj("blob", b.subarray(at, at + P.chunk_size)); objs.push(o); chunks.push(o[0]); }
      const list = await obj("chunks", encodeChunks({ size: b.length, sha: await objectSha("blob", b), chunks }));
      objs.push(list);
      items.push({ name, kind: "file", sha: await objectSha("blob", b), size: b.length, chunks: list[0] });
    } else {
      const o = await obj("blob", b);
      objs.push(o);
      items.push({ name, kind: "file", sha: o[0], size: b.length });
    }
  }
  const t = await obj("tree", encodeTree(items));
  const c = await obj("commit", encodeCommit({ v: 1, tree: t[0], parent, device: "d", device_name: "Mac", time: 1764000000000, message: "m", enc: "none", format: 6, app: "test" }));
  objs.push(t, c);
  return { sha: c[0], objs };
}

const push = (t: string, lib: string, p: Push, objs: Obj[]) => call(t, "POST", `/v1/libraries/${lib}/commit`, encodeFramed(p, objs));

async function changes(t: string, lib: string, body: object) {
  const r = await call(t, "POST", `/v1/libraries/${lib}/changes`, body);
  expect(r.status).toBe(200);
  const [head, objs] = decodeFramed<Changes>(new Uint8Array(await r.arrayBuffer()));
  return { ...head, meta: objs.filter(([, k]) => k !== "blob").map(([s, k]) => [s, k]), blobs: new Map(objs.filter(([, k]) => k === "blob").map(([s, , b]) => [s, new TextDecoder().decode(b)])) };
}

async function device(email: string, id: string): Promise<string> {
  const r = await call(null, "POST", "/v1/auth/google", { id_token: `dev:${email}`, device_id: id, device_name: id, platform: "macos" });
  return ((await r.json()) as SignedIn).token;
}

describe("push in one request", () => {
  it("stores the objects and moves the head, indexed and logged as a head move is", async () => {
    const t = await signIn("push@example.com");
    const lib = await newLibrary(t);
    const c1 = await made({ "a.md": "a", "b.md": "b" }, null);
    let r = await push(t, lib, { expect: null, commit: c1.sha }, c1.objs);
    expect(r.status).toBe(200);
    expect(await r.json()).toEqual({ commit: c1.sha, seq: 1 });
    // Resending objects it has is harmless; only the head move counts.
    const c2 = await made({ "a.md": "a", "b.md": "b2" }, c1.sha);
    r = await push(t, lib, { expect: c1.sha, commit: c2.sha }, [...c1.objs.slice(0, 2), ...c2.objs]);
    expect(await r.json()).toEqual({ commit: c2.sha, seq: 2 });
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: c2.objs.map((o) => o[0]) })).json()).toEqual({ missing: [] });
    const log = await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json() as any;
    expect(log.commits.map((c: any) => c.commit)).toEqual([c2.sha, c1.sha]);
    const hist = await eventually(async () => (await call(t, "POST", `/v1/libraries/${lib}/history`, { path: "b.md" })).json() as Promise<any>, (h) => h.versions.length === 2);
    expect(hist.versions.map((v: any) => v.commit)).toEqual([c2.sha, c1.sha]);
    const row = await eventually(() => E.DB.prepare("SELECT head, seq, bytes, files FROM libraries WHERE id = ?").bind(lib).first(), (x: any) => x.seq === 2);
    expect(row).toMatchObject({ head: c2.sha, bytes: 3, files: 2 });
  });

  it("answers head_moved with the head, missing_objects with the missing, and stores nothing past the space", async () => {
    const t = await signIn("push-refused@example.com");
    const lib = await newLibrary(t);
    const c1 = await made({ "a.md": "a" }, null);
    await push(t, lib, { expect: null, commit: c1.sha }, c1.objs);
    // From a stale head: 409 with where the head is.
    const stale = await made({ "a.md": "x" }, null);
    let r = await push(t, lib, { expect: null, commit: stale.sha }, stale.objs);
    expect(r.status).toBe(409);
    expect(await r.json()).toMatchObject({ error: { code: "head_moved", head: { commit: c1.sha, seq: 1 } } });
    // The plain head move says so too.
    r = await call(t, "POST", `/v1/libraries/${lib}/head`, { expect: null, commit: stale.sha });
    expect(await r.json()).toMatchObject({ error: { code: "head_moved", head: { commit: c1.sha, seq: 1 } } });
    // A blob left out: named, the head unchanged; sent again, it goes through.
    const c2 = await made({ "a.md": "a2" }, c1.sha);
    r = await push(t, lib, { expect: c1.sha, commit: c2.sha }, c2.objs.slice(1));
    expect(r.status).toBe(409);
    expect(await r.json()).toMatchObject({ error: { code: "missing_objects", missing: [c2.objs[0][0]] } });
    r = await push(t, lib, { expect: c1.sha, commit: c2.sha }, c2.objs.slice(0, 1));
    expect(await r.json()).toEqual({ commit: c2.sha, seq: 2 });
    // Objects that don't match their ids, bad framing, too many objects.
    const bad: Obj = [c2.objs[0][0], "blob", enc.encode("not it")];
    expect((await push(t, lib, { expect: c2.sha, commit: c2.sha }, [bad])).status).toBe(400);
    expect((await call(t, "POST", `/v1/libraries/${lib}/commit`, enc.encode("{\"expect\":null}"))).status).toBe(400);
    const many = await Promise.all(Array.from({ length: P.max_upload_objects + 1 }, (_, i) => obj("blob", enc.encode(`m${i}`))));
    expect((await push(t, lib, { expect: c2.sha, commit: c2.sha }, many)).status).toBe(400);
    // Past the space: refused before anything is stored.
    const user = await userOf(t);
    await inDO(accountStub(user), (o) => o.setQuota(o.used() + 5));
    const c3 = await made({ "a.md": "a2", "big.md": "x".repeat(100) }, c2.sha);
    r = await push(t, lib, { expect: c2.sha, commit: c3.sha }, c3.objs);
    expect(r.status).toBe(413);
    expect(await r.json()).toMatchObject({ error: { code: "quota_exceeded" } });
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: [c3.sha] })).json()).toEqual({ missing: [c3.sha] });
    expect(await (await call(t, "GET", `/v1/libraries/${lib}/head`)).json()).toEqual({ commit: c2.sha, seq: 2 });
  });

  it("keeps libraries and objects to their account, and the commit rate limit", async () => {
    const a = await signIn("push-a@example.com"), b = await signIn("push-b@example.com");
    const lib = await newLibrary(a);
    const c1 = await made({ "a.md": "a" }, null);
    expect((await push(b, lib, { expect: null, commit: c1.sha }, c1.objs)).status).toBe(404);
    expect((await call(b, "POST", `/v1/libraries/${lib}/changes`, { from: null })).status).toBe(404);
    // B's upload went nowhere: A still lacks the objects.
    expect(await (await call(a, "POST", "/v1/objects/missing", { shas: [c1.sha] })).json()).toEqual({ missing: [c1.sha] });
    let head: string | null = null;
    for (let i = 0; i < P.commits_per_window; i++) {
      const c = await made({ "a.md": `v${i}` }, head);
      const r = await push(a, lib, { expect: head, commit: c.sha }, c.objs);
      expect(r.status).toBe(200);
      head = c.sha;
    }
    const c = await made({ "a.md": "one too many" }, head);
    const r = await push(a, lib, { expect: head, commit: c.sha }, c.objs);
    expect(r.status).toBe(429);
    expect(await r.json()).toMatchObject({ error: { code: "rate_limited" } });
  });

  it("tells the other devices on the live feed, not the one that pushed", async () => {
    const mac = await device("push-live@example.com", "mac"), pc = await device("push-live@example.com", "pc");
    const lib = await newLibrary(mac);
    const open = async (t: string) => {
      const r = await SELF.fetch(`https://api.test/v1/libraries/${lib}/live`, { headers: { Upgrade: "websocket", Authorization: `Bearer ${t}`, [P.headers.protocol]: "1" } });
      const ws = r.webSocket!;
      const got: Head[] = [];
      ws.addEventListener("message", (e) => { got.push(JSON.parse(e.data as string)); });
      ws.accept();
      return { ws, got };
    };
    const [m, p] = [await open(mac), await open(pc)];
    await eventually(async () => m.got.length + p.got.length, (n) => n === 2);
    const c1 = await made({ "a.md": "a" }, null);
    expect((await push(mac, lib, { expect: null, commit: c1.sha }, c1.objs)).status).toBe(200);
    await eventually(async () => p.got.length, (n) => n === 2);
    expect(p.got[1]).toEqual({ type: "head", commit: c1.sha, seq: 1 });
    expect(m.got.length).toBe(1);
    m.ws.close(); p.ws.close();
  });

  it("sends the changes and small contents with the head to a device that takes them", async () => {
    const mac = await device("push-fed@example.com", "mac"), pc = await device("push-fed@example.com", "pc"), web = await device("push-fed@example.com", "web");
    const lib = await newLibrary(mac);
    const open = async (t: string, caps: string) => {
      const r = await SELF.fetch(`https://api.test/v1/libraries/${lib}/live${caps}`, { headers: { Upgrade: "websocket", Authorization: `Bearer ${t}`, [P.headers.protocol]: "1" } });
      const ws = r.webSocket!;
      const got: (string | ArrayBuffer)[] = [];
      ws.addEventListener("message", (e) => { got.push(e.data as string | ArrayBuffer); });
      ws.accept();
      return { ws, got };
    };
    const [p, w] = [await open(pc, "?caps=changes"), await open(web, "")];
    await eventually(async () => p.got.length + w.got.length, (n) => n === 2);
    const c1 = await made({ "a.md": "one", "b.md": "two" }, null);
    expect((await push(mac, lib, { expect: null, commit: c1.sha }, c1.objs)).status).toBe(200);
    await eventually(async () => p.got.length + w.got.length, (n) => n === 4);
    expect(JSON.parse(w.got[1] as string)).toEqual({ type: "head", commit: c1.sha, seq: 1 });
    const bin = p.got[1];
    expect(typeof bin).not.toBe("string");
    const [f, objs] = decodeFramed<Fed>(new Uint8Array(await (bin as unknown as Blob).arrayBuffer()));
    expect(f).toMatchObject({ from: null, to: c1.sha, head: { commit: c1.sha, seq: 1 } });
    expect(f.changes!.map((c) => c.path).sort()).toEqual(["a.md", "b.md"]);
    const kinds = objs.map(([, k]) => k);
    expect(kinds.filter((k) => k === "commit").length).toBe(1);
    expect(kinds.filter((k) => k === "blob").length).toBe(2);
    expect(objs.find(([s]) => s === c1.sha)).toBeTruthy();
    p.ws.close(); w.ws.close();
  });
});

describe("who else is on the feed", () => {
  it("tells a feed that asks how many other devices are there, as they come and go", async () => {
    const mac = await device("peers@example.com", "mac"), pc = await device("peers@example.com", "pc");
    const lib = await newLibrary(mac);
    const open = async (t: string, caps: string) => {
      const r = await SELF.fetch(`https://api.test/v1/libraries/${lib}/live${caps}`, { headers: { Upgrade: "websocket", Authorization: `Bearer ${t}`, [P.headers.protocol]: "1" } });
      const ws = r.webSocket!;
      const peers: number[] = [];
      ws.addEventListener("message", (e) => { const m = JSON.parse(e.data as string); if (m.type === "peers") peers.push(m.devices); });
      ws.accept();
      return { ws, peers };
    };
    const m = await open(mac, "?caps=changes,peers");
    await eventually(async () => m.peers.length, (n) => n === 1);
    expect(m.peers).toEqual([0]);
    // The same device twice is still one; an old feed (no caps) is told nothing.
    const m2 = await open(mac, "");
    await eventually(async () => m.peers.length, (n) => n === 2);
    expect(m.peers[1]).toBe(0);
    expect(m2.peers).toEqual([]);
    const p = await open(pc, "?caps=peers");
    await eventually(async () => p.peers.length + m.peers.length, (n) => n === 4);
    expect([m.peers[2], p.peers[0]]).toEqual([1, 1]);
    p.ws.close();
    await eventually(async () => m.peers.length, (n) => n >= 4);
    expect(m.peers.at(-1)).toBe(0);
    m.ws.close(); m2.ws.close();
  });
});

describe("pull in one request", () => {
  it("lists the changes with the small contents inline, and the head", async () => {
    const t = await signIn("pull@example.com");
    const lib = await newLibrary(t);
    const c1 = await commit(t, { "a.md": "a", "d": { "x.md": "x", "y.md": "y" }, "gone.md": "g" }, null);
    await move(t, lib, null, c1);
    const c2 = await commit(t, { "a.md": "a", "d": { "x.md": "x2", "y.md": "y" }, "new.md": "nn" }, c1);
    const h2 = await move(t, lib, c1, c2);
    const sha = (s: string) => objectSha("blob", enc.encode(s));
    // `to` left out: up to the head.
    let r = await changes(t, lib, { from: c1 });
    expect(r.head).toEqual(h2);
    expect(r.to).toBe(c2);
    expect(r.changes).toEqual([
      { path: "d/x.md", before: await sha("x"), sha: await sha("x2"), size: 2 },
      { path: "gone.md", before: await sha("g"), sha: null, size: 0 },
      { path: "new.md", before: null, sha: await sha("nn"), size: 2 },
    ]);
    expect(r.blobs).toEqual(new Map([[await sha("x2"), "x2"], [await sha("nn"), "nn"]]));
    // The new commit and the trees it adds (the root and d), not the ones it shares.
    expect(r.meta.map(([, k]) => k)).toEqual(["commit", "tree", "tree"]);
    expect(r.meta[0][0]).toBe(c2);
    // Nothing new: an empty list, no contents.
    r = await changes(t, lib, { from: c2 });
    expect([r.changes, r.blobs.size, r.head.seq]).toEqual([[], 0, 2]);
    // From nothing: every file; backwards works too.
    r = await changes(t, lib, { from: null, to: c1 });
    expect(r.changes!.map((c) => c.path)).toEqual(["a.md", "d/x.md", "d/y.md", "gone.md"]);
    r = await changes(t, lib, { from: c2, to: c1 });
    expect(r.changes!.find((c) => c.path === "new.md")).toMatchObject({ before: await sha("nn"), sha: null });
    // An unknown commit: no list (the device compares the trees itself).
    r = await changes(t, lib, { from: await sha("not a commit") });
    expect([r.changes, r.head.commit]).toEqual([null, c2]);
    expect((await call(t, "POST", `/v1/libraries/${lib}/changes`, { from: "nope" })).status).toBe(400);
  });

  it("sends contents up to the budget, smallest first, and never a chunked file's", async () => {
    const t = await signIn("pull-budget@example.com");
    const lib = await newLibrary(t);
    const c1 = await commit(t, { "keep.md": "k" }, null);
    await move(t, lib, null, c1);
    const big = new Uint8Array(P.chunk_size + 10).fill(7);
    const c2 = await commit(t, { "keep.md": "k", "s.md": "12", "m.md": "123456", "l.md": "1234567890", "big.bin": big }, c1);
    await move(t, lib, c1, c2);
    const r = await changes(t, lib, { from: c1, budget: 9 });
    expect(r.changes!.map((c) => c.path)).toEqual(["big.bin", "l.md", "m.md", "s.md"]);
    const bigItem = r.changes!.find((c) => c.path === "big.bin")!;
    expect(bigItem.chunks).toMatch(/^[0-9a-f]{40}$/);
    expect(bigItem.size).toBe(big.length);
    // 2 + 6 fit in 9; 10 doesn't; the chunked file is fetched on its own.
    expect([...r.blobs.values()]).toEqual(["12", "123456"]);
    const all = await changes(t, lib, { from: c1 });
    expect(all.blobs.size).toBe(3);
    const none = await changes(t, lib, { from: c1, budget: 0 });
    expect(none.blobs.size).toBe(0);
  });

  it("leaves a difference too big to work out to the device", async () => {
    const t = await signIn("pull-wide@example.com");
    const lib = await newLibrary(t);
    const user = await userOf(t);
    // More directories than one answer reads, written straight into the account.
    const dirs: Item[] = [];
    for (let i = 0; i < 450; i++) {
      const b = enc.encode(JSON.stringify([{ name: "x.md", kind: "file", sha: await objectSha("blob", enc.encode(`${i}`)), size: 1 }]));
      dirs.push({ name: `d${String(i).padStart(3, "0")}`, kind: "dir", sha: await objectSha("tree", b) });
      await inDO(accountStub(user), (o) => o.putSmall(dirs[i].sha, "tree", b.buffer));
    }
    const root = await put(t, "tree", encodeTree(dirs));
    const c = await put(t, "commit", encodeCommit({ v: 1, tree: root, parent: null, device: "d", device_name: "Mac", time: 1, message: "m", enc: "none", format: 6, app: "test" }));
    const r = await changes(t, lib, { from: null, to: c });
    expect(r.changes).toBe(null);
  });
});
