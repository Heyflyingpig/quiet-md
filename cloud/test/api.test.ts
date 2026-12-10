// The API end to end inside workerd (Miniflare): sign-in, libraries,
// objects and the head, with the rules sync depends on.
import { SELF, env, runInDurableObject } from "cloudflare:test";
import { INLINE_BLOB } from "../api/src/account";
import { describe, expect, it } from "vitest";
import { P, encodeBatch, type Head, type Library, type SignedIn } from "../shared/api";
import { encodeCommit, encodeTree, objectSha, type Item, type Kind } from "../shared/objects";

const enc = new TextEncoder();
const BASE = "https://api.test";

async function call(token: string | null, method: string, path: string, body?: unknown, headers: Record<string, string> = {}) {
  const h: Record<string, string> = { [P.headers.protocol]: "1", ...headers };
  if (token) h.Authorization = `Bearer ${token}`;
  const b = body instanceof Uint8Array ? body : body === undefined ? undefined : JSON.stringify(body);
  return SELF.fetch(`${BASE}${path}`, { method, headers: h, body: b });
}

async function signIn(email: string): Promise<string> {
  const r = await call(null, "POST", "/v1/auth/google", { id_token: `dev:${email}`, device_id: `dev-${email}`, device_name: "Mac", platform: "macos" });
  expect(r.status).toBe(200);
  return ((await r.json()) as SignedIn).token;
}

async function put(token: string, kind: Kind, bytes: Uint8Array) {
  const sha = await objectSha(kind, bytes);
  const r = await call(token, "PUT", `/v1/objects/${sha}`, bytes, { [P.headers.object]: kind });
  return { sha, status: r.status };
}

/** A commit of `files` (path at the top level → contents) on `parent`, all objects uploaded. */
async function commit(token: string, files: Record<string, string>, parent: string | null, upload = true) {
  const items: Item[] = [];
  for (const [name, text] of Object.entries(files)) {
    const b = enc.encode(text);
    const sha = upload ? (await put(token, "blob", b)).sha : await objectSha("blob", b);
    items.push({ name, kind: "file", sha, size: b.length });
  }
  const tree = await put(token, "tree", encodeTree(items));
  const c = await put(token, "commit", encodeCommit({ v: 1, tree: tree.sha, parent, device: "d", device_name: "Mac", time: 1, message: "m", enc: "none", format: 6, app: "test" }));
  return c.sha;
}

async function newLibrary(token: string): Promise<string> {
  const r = await call(token, "POST", "/v1/libraries", { name: "Quiet.md", format: 6 });
  expect(r.status).toBe(201);
  return ((await r.json()) as Library).id;
}

describe("api", () => {
  it("answers status without signing in, and wants the protocol header", async () => {
    expect((await SELF.fetch(`${BASE}/v1/status`)).status).toBe(200);
    const r = await SELF.fetch(`${BASE}/v1/me`);
    expect(r.status).toBe(426);
    expect(await r.json()).toMatchObject({ error: { code: "upgrade_required" } });
    expect((await call("qs_nope", "GET", "/v1/me")).status).toBe(401);
  });

  it("signs in once per Google account", async () => {
    const a = await signIn("a@example.com"), b = await signIn("a@example.com");
    expect(a).not.toBe(b);
    const me1 = await (await call(a, "GET", "/v1/me")).json() as any, me2 = await (await call(b, "GET", "/v1/me")).json() as any;
    expect(me1.user.id).toBe(me2.user.id);
    expect(me1.usage.quota).toBe(P.quota_bytes);
    await call(a, "POST", "/v1/auth/logout");
    expect((await call(a, "GET", "/v1/me")).status).toBe(401);
  });

  it("moves a head by compare-and-swap, once its objects are stored", async () => {
    const t = await signIn("head@example.com");
    const lib = await newLibrary(t);
    expect(await (await call(t, "GET", `/v1/libraries/${lib}/head`)).json()).toEqual({ commit: null, seq: 0 });
    const c1 = await commit(t, { "a.md": "a" }, null);
    let r = await call(t, "POST", `/v1/libraries/${lib}/head`, { expect: null, commit: c1 });
    expect(await r.json()).toEqual({ commit: c1, seq: 1 });
    // From a stale head: 409 with the head.
    const c2 = await commit(t, { "a.md": "a2" }, null);
    r = await call(t, "POST", `/v1/libraries/${lib}/head`, { expect: null, commit: c2 });
    expect(r.status).toBe(409);
    expect(await r.json()).toMatchObject({ error: { code: "head_moved" } });
    // A commit whose blob isn't there.
    const c3 = await commit(t, { "a.md": "never uploaded" }, c1, false);
    r = await call(t, "POST", `/v1/libraries/${lib}/head`, { expect: c1, commit: c3 });
    expect(r.status).toBe(409);
    expect(await r.json()).toMatchObject({ error: { code: "missing_objects", missing: [await objectSha("blob", enc.encode("never uploaded"))] } });
    // Missing reports it, and after uploading it the move goes through.
    const blob = await objectSha("blob", enc.encode("never uploaded"));
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: [blob, c1] })).json()).toEqual({ missing: [blob] });
    await put(t, "blob", enc.encode("never uploaded"));
    r = await call(t, "POST", `/v1/libraries/${lib}/head`, { expect: c1, commit: c3 });
    expect(((await r.json()) as Head).seq).toBe(2);
    const log = await (await call(t, "GET", `/v1/libraries/${lib}/log`)).json() as any;
    expect(log.commits.map((c: any) => c.commit)).toEqual([c3, c1]);
  });

  it("checks objects against their ids and keeps accounts apart", async () => {
    const a = await signIn("one@example.com"), b = await signIn("two@example.com");
    const sha = await objectSha("blob", enc.encode("x"));
    expect((await call(a, "PUT", `/v1/objects/${sha}`, enc.encode("not x"), { [P.headers.object]: "blob" })).status).toBe(400);
    expect((await put(a, "blob", enc.encode("secret"))).status).toBe(200);
    const s = await objectSha("blob", enc.encode("secret"));
    expect((await call(a, "GET", `/v1/objects/${s}`)).status).toBe(200);
    expect((await call(b, "GET", `/v1/objects/${s}`)).status).toBe(404);
    const lib = await newLibrary(a);
    expect((await call(b, "GET", `/v1/libraries/${lib}/head`)).status).toBe(404);
    // Batch: framed objects, only those it has.
    const r = await call(a, "POST", "/v1/objects/batch", { shas: [s, sha] });
    expect(new TextDecoder().decode(await r.arrayBuffer())).toBe(`${s} blob 6\nsecret`);
  });

  it("takes many objects in one upload, all or none", async () => {
    const t = await signIn("upload@example.com");
    const a = enc.encode("aaa"), b = enc.encode("bb");
    const tree = encodeTree([{ name: "a.md", kind: "file", sha: await objectSha("blob", a), size: 3 }]);
    const body = encodeBatch([[await objectSha("blob", a), "blob", a], [await objectSha("blob", b), "blob", b], [await objectSha("tree", tree), "tree", tree]]);
    expect((await call(t, "POST", "/v1/objects/upload", body)).status).toBe(200);
    expect(await (await call(t, "POST", "/v1/objects/missing", { shas: [await objectSha("blob", a), await objectSha("tree", tree)] })).json()).toEqual({ missing: [] });
    const bad = encodeBatch([[await objectSha("blob", a), "blob", b]]);
    expect((await call(t, "POST", "/v1/objects/upload", bad)).status).toBe(400);
  });

  it("keeps small blobs in the account and bigger ones in R2, read back the same way", async () => {
    const t = await signIn("inline@example.com");
    const user = ((await (await call(t, "GET", "/v1/me")).json()) as any).user.id;
    const small = enc.encode("a note"), big = new Uint8Array(INLINE_BLOB + 1).fill(120), edge = new Uint8Array(INLINE_BLOB).fill(121);
    const [s, b, e] = [(await put(t, "blob", small)).sha, (await put(t, "blob", big)).sha, await objectSha("blob", edge)];
    expect((await call(t, "POST", "/v1/objects/upload", encodeBatch([[e, "blob", edge]]))).status).toBe(200);
    const inR2 = async (sha: string) => (await (env as any).OBJECTS.list({ prefix: `u/${user}/o/${sha}` })).objects.length;
    expect([await inR2(s), await inR2(e), await inR2(b)]).toEqual([0, 0, 1]);
    for (const [sha, bytes] of [[s, small], [e, edge], [b, big]] as const) {
      for (const hint of [{}, { [P.headers.object]: "blob" }]) {
        const r = await call(t, "GET", `/v1/objects/${sha}`, undefined, hint);
        expect([r.status, r.headers.get(P.headers.object), new Uint8Array(await r.arrayBuffer()).length]).toEqual([200, "blob", bytes.length]);
      }
    }
    const r = await call(t, "POST", "/v1/objects/batch", { shas: [s, b] });
    expect(new TextDecoder().decode((await r.arrayBuffer()).slice(0, 60))).toContain(`${s} blob 6\na note`);
  });

  it("refuses uploads past the account's space", async () => {
    const t = await signIn("full@example.com");
    const me = await (await call(t, "GET", "/v1/me")).json() as any;
    const ns = (env as any).ACCOUNT as DurableObjectNamespace;
    const run = (runInDurableObject as unknown) as (stub: unknown, f: (o: any) => unknown) => Promise<unknown>;
    await run(ns.get(ns.idFromName(me.user.id)), (o) => o.setQuota(10));
    const r = await call(t, "PUT", `/v1/objects/${await objectSha("blob", enc.encode("x".repeat(11)))}`, enc.encode("x".repeat(11)), { [P.headers.object]: "blob" });
    expect(r.status).toBe(413);
    expect(await r.json()).toMatchObject({ error: { code: "quota_exceeded" } });
  });
});
