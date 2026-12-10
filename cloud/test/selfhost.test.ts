// A self-hosted server (docs/design/cloud-self-host.md) inside workerd, as
// api/wrangler.selfhost.jsonc deploys it: D1 migrating itself, pairing with
// the key and with one-time codes, revoking and changing the key, Google and
// Apple gone, blobs in the Blobs Durable Object instead of R2, the web
// client's CORS and WebSocket token, and a sync end to end on top.
import { SELF, env, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { P, decodeFramed, encodeFramed, type Changes, type Head, type NewKey, type PairCode, type SignedIn, type Status } from "../shared/api";
import { encodeCommit, encodeTree, objectSha, type Item } from "../shared/objects";
import { doBucket, PIECE, withObjects } from "../api/src/blobs";
import { statements } from "../api/src/selfhost";
import { MIGRATIONS } from "../api/src/migrations.gen";
import { BASE, call, commit, enc, newLibrary, put } from "./helpers";

const E = env as any;
const KEY = "qk_test_key_for_the_tests_only_000000";

async function pair(secret: string, device = "mac", ip?: string) {
  return call(null, "POST", "/v1/auth/pair", { secret, device_id: `id-${device}`, device_name: device, platform: "macos" }, ip ? { "CF-Connecting-IP": ip } : {});
}
async function token(secret = KEY, device = "mac"): Promise<string> {
  const r = await pair(secret, device);
  expect(r.status).toBe(200);
  return ((await r.json()) as SignedIn).token;
}

describe("a self-hosted server", () => {
  it("migrates its own D1, once, in wrangler's table", async () => {
    const s = (await (await call(null, "GET", "/v1/status")).json()) as Status;
    expect(s.mode).toBe("selfhost");
    expect(s.server).toMatchObject({ version: "dev", storage: "do", key: "set", region: "auto", quota: 4 * 1024 ** 3 });
    // The status doesn't wait for the migrations (they run after it); anything else does.
    expect((await call(null, "GET", "/")).status).toBe(200);
    const names = (await E.DB.prepare("SELECT name FROM d1_migrations ORDER BY id").all()).results.map((r: any) => r.name);
    expect(names).toEqual(MIGRATIONS.map((m) => m.name));
    expect(await E.DB.prepare("SELECT COUNT(*) AS n FROM selfhost").first("n")).toBe(0);
  });

  it("splits a migration into its statements, comments gone", () => {
    expect(statements("-- a\nCREATE TABLE a (x TEXT -- c\n);\n\nCREATE INDEX i ON a(x);\n")).toEqual(["CREATE TABLE a (x TEXT \n)", "CREATE INDEX i ON a(x)"]);
    for (const m of MIGRATIONS) expect(statements(m.sql).length).toBeGreaterThan(0);
  });

  it("pairs a device with its key, refuses other secrets", async () => {
    const r = await pair(KEY);
    expect(r.status).toBe(200);
    const s = (await r.json()) as SignedIn;
    expect(s.token).toMatch(/^qs_/);
    expect(s.user).toMatchObject({ id: "u_owner", plan: "self" });
    expect((await pair("qk_not_the_key_at_all_0000000000000")).status).toBe(401);
    expect((await pair("")).status).toBe(400);
    const me = await (await call(s.token, "GET", "/v1/me")).json() as any;
    expect(me.user.id).toBe("u_owner");
    expect(me.usage.quota).toBe(4 * 1024 ** 3);
    expect(me.sign_ins).toEqual([]);
    // Every device is the one account.
    const other = await token(KEY, "phone");
    expect(((await (await call(other, "GET", "/v1/me")).json()) as any).user.id).toBe("u_owner");
  });

  it("counts wrong keys per address", async () => {
    let last = 0;
    for (let i = 0; i < P.auth_per_ip_per_minute + 1; i++) last = (await pair("qk_wrong_wrong_wrong_wrong_wrong_wr", "x", "203.0.113.9")).status;
    expect(last).toBe(429);
    expect((await pair(KEY, "x", "203.0.113.9")).status).toBe(429);
  });

  it("has no Google, Apple or account deletion", async () => {
    expect((await call(null, "POST", "/v1/auth/google", { id_token: "dev:a@b.c", device_id: "d", device_name: "d", platform: "macos" })).status).toBe(404);
    expect((await call(null, "POST", "/v1/auth/apple", { identity_token: "x", nonce: "n", device_id: "d", device_name: "d", platform: "ios" })).status).toBe(404);
    expect((await call(null, "POST", "/v1/auth/email/start", { email: "a@b.c" })).status).toBe(404);
    expect((await call(null, "POST", "/v1/auth/email/verify", { email: "a@b.c", code: "123456", device_id: "d", device_name: "d", platform: "macos" })).status).toBe(404);
    const t = await token();
    expect((await call(t, "POST", "/v1/me/sign-ins", { provider: "google", id_token: "x" })).status).toBe(404);
    expect((await call(t, "DELETE", "/v1/me", { confirm: "" })).status).toBe(403);
  });

  it("makes one-time pairing codes on a connected device", async () => {
    const t = await token();
    expect((await call(null, "POST", "/v1/pair")).status).toBe(401);
    const r = await call(t, "POST", "/v1/pair");
    expect(r.status).toBe(200);
    const p = (await r.json()) as PairCode;
    expect(p.code).toMatch(/^qp_[a-z2-7]{26}$/);
    expect(p.link).toBe(`${BASE}/pair#${p.code}`);
    expect(p.expires).toBeGreaterThan(Date.now() + 9 * 60_000);
    expect((await pair(p.code, "ipad")).status).toBe(200);
    expect((await pair(p.code, "thief")).status).toBe(401);
    // Expired codes don't work either.
    const q = (await (await call(t, "POST", "/v1/pair")).json()) as PairCode;
    await E.DB.prepare("UPDATE pair_codes SET expires_at = ? WHERE used_at IS NULL").bind(Date.now() - 1).run();
    expect((await pair(q.code, "late")).status).toBe(401);
    // Only the code's hash is kept.
    const rows = (await E.DB.prepare("SELECT hash FROM pair_codes").all()).results as { hash: string }[];
    expect(rows.every((x) => /^[0-9a-f]{64}$/.test(x.hash) && x.hash !== q.code)).toBe(true);
  });

  it("lists and removes devices; a removed one is out at once", async () => {
    const mine = await token(KEY, "laptop"), lost = await token(KEY, "lost phone");
    const list = ((await (await call(mine, "GET", "/v1/sessions")).json()) as any).sessions as { id: string; device_name: string; current: boolean }[];
    const gone = list.find((s) => s.device_name === "lost phone")!;
    expect(list.find((s) => s.current)!.device_name).toBe("laptop");
    expect((await call(mine, "DELETE", `/v1/sessions/${gone.id}`)).status).toBe(200);
    expect((await call(lost, "GET", "/v1/me")).status).toBe(401);
    expect((await call(mine, "GET", "/v1/me")).status).toBe(200);
  });

  it("changes its key: the old one stops working, devices stay", async () => {
    const t = await token();
    const r = await call(t, "POST", "/v1/selfhost/key");
    expect(r.status).toBe(200);
    const k = (await r.json()) as NewKey;
    expect(k.key).toMatch(/^qk_[a-z2-7]{52}$/);
    expect(k.link).toBe(`${BASE}/pair#${k.key}`);
    expect((await pair(KEY)).status).toBe(401);
    expect((await pair(k.key)).status).toBe(200);
    expect((await call(t, "GET", "/v1/me")).status).toBe(200);
    expect(await E.DB.prepare("SELECT v FROM selfhost WHERE k = 'key_hash'").first("v")).not.toBe(k.key);
    // Back to QUIET_KEY for the other tests (as the README says to do after losing it).
    await E.DB.prepare("DELETE FROM selfhost WHERE k = 'key_hash'").run();
    expect((await pair(KEY)).status).toBe(200);
  });

  it("refuses a short QUIET_KEY and says why", async () => {
    const { keyState } = await import("../api/src/selfhost");
    expect((await keyState({ ...E, QUIET_KEY: "short" })).state).toBe("weak");
    expect((await keyState({ ...E, QUIET_KEY: "" })).state).toBe("missing");
  });

  it("shows its own pages, with nothing of the person's", async () => {
    const home = await SELF.fetch(`${BASE}/`);
    expect(home.status).toBe(200);
    expect(home.headers.get("Content-Security-Policy")).toContain("default-src 'none'");
    const text = await home.text();
    expect(text).toContain("Quiet sync server");
    expect(text).not.toContain(KEY);
    const p = await SELF.fetch(`${BASE}/pair`);
    expect(p.status).toBe(200);
    const pt = await p.text();
    expect(pt).toContain("Open this link in Quiet");
    // Its button is made from the # part by its one script, allowed by this response's nonce alone.
    const nonce = pt.match(/<script nonce="([0-9a-f]{32})">/)![1];
    expect(p.headers.get("Content-Security-Policy")).toContain(`script-src 'nonce-${nonce}'`);
    expect(pt).toContain("quietmd://open?view=sync&connect=");
    expect(home.headers.get("Content-Security-Policy")).not.toContain("script-src");
    // A key in QUIET_KEY: no setting up here, a form for the link instead.
    expect(text).not.toContain('action="/setup"');
    expect(text).toContain('action="/link"');
  });

  it("is set up from its own page right after a deploy with no key (the Deploy button), by whoever comes first, and only then", async () => {
    const { default: api } = await import("../api/src/index");
    const { claimOpen, appLink } = await import("../api/src/selfhost");
    const cx = { waitUntil() {}, passThroughOnException() {}, props: {} } as unknown as ExecutionContext;
    const fresh = { ...E, QUIET_KEY: undefined, CF_VERSION_METADATA: { id: "v", timestamp: new Date().toISOString() } };
    const stale = { ...fresh, CF_VERSION_METADATA: { id: "v", timestamp: new Date(Date.now() - 61 * 60_000).toISOString() } };
    const go = (env: any, path: string, init: RequestInit = {}, lang = "zh-CN,zh;q=0.9") => api.fetch(new Request(`${BASE}${path}`, { ...init, headers: { "Accept-Language": lang, ...(init.headers ?? {}) } }), env, cx);
    expect(claimOpen(fresh) && !claimOpen(stale) && !claimOpen({ ...E, CF_VERSION_METADATA: undefined })).toBe(true);
    await E.DB.prepare("DELETE FROM selfhost WHERE k = 'key_hash'").run();
    // No key, deployed a while ago: the page says how, nothing to click.
    let page = await (await go(stale, "/")).text();
    expect(page).toContain("QUIET_KEY");
    expect(page).not.toContain('action="/setup"');
    expect((await go(stale, "/setup", { method: "POST" })).status).toBe(409);
    // Just deployed: one button; it makes the key and shows the link and the button to Quiet, once.
    page = await (await go(fresh, "/")).text();
    expect(page).toContain('action="/setup"');
    expect(page).toContain("设置这台服务器");
    const r = await go(fresh, "/setup", { method: "POST" });
    expect(r.status).toBe(200);
    expect(r.headers.get("Cache-Control")).toBe("no-store");
    const html = await r.text();
    const key = html.match(/\/pair#(qk_[a-z2-7]{52})/)![1];
    expect(html).toContain(appLink(`${BASE}/pair#${key}`).replace(/&/g, "&#38;"));
    expect((await pair(key, "claimed")).status).toBe(200);
    // Whoever comes second gets nothing; the page no longer offers it.
    expect((await go(fresh, "/setup", { method: "POST" })).status).toBe(409);
    expect(await (await go(fresh, "/")).text()).not.toContain('action="/setup"');
    // The key typed on the page gives the link again; another doesn't.
    const form = (k: string) => go(fresh, "/link", { method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" }, body: `key=${encodeURIComponent(k)}` }, "en");
    expect(await (await form(key)).text()).toContain(`/pair#${key}`);
    expect((await form("qk_not_it_0000000000000000000")).status).toBe(401);
    // Back to QUIET_KEY for the other tests.
    await E.DB.prepare("DELETE FROM selfhost WHERE k IN ('key_hash', 'key_set_at')").run();
    expect((await pair(KEY)).status).toBe(200);
  });

  it("lets app.quiet.md's page call it, and no other site", async () => {
    const pre = await SELF.fetch(`${BASE}/v1/me`, { method: "OPTIONS", headers: { Origin: "https://app.quiet.md", "Access-Control-Request-Method": "GET", "Access-Control-Request-Headers": "authorization,quiet-protocol" } });
    expect(pre.status).toBe(204);
    expect(pre.headers.get("Access-Control-Allow-Origin")).toBe("https://app.quiet.md");
    expect(pre.headers.get("Access-Control-Allow-Headers")).toContain("Authorization");
    expect((await SELF.fetch(`${BASE}/v1/me`, { method: "OPTIONS", headers: { Origin: "https://evil.example" } })).status).toBe(403);
    const t = await token();
    const r = await call(t, "GET", "/v1/me", undefined, { Origin: "https://app.quiet.md" });
    expect(r.headers.get("Access-Control-Allow-Origin")).toBe("https://app.quiet.md");
    const bad = await call(t, "GET", "/v1/me", undefined, { Origin: "https://evil.example" });
    expect(bad.headers.get("Access-Control-Allow-Origin")).toBeNull();
  });

  it("takes the web client's token in the WebSocket's subprotocol", async () => {
    const t = await token();
    const lib = await newLibrary(t);
    const r = await SELF.fetch(`${BASE}/v1/libraries/${lib}/live?protocol=1&device=browser-tab-1`, { headers: { Upgrade: "websocket", "Sec-WebSocket-Protocol": `quiet, bearer.${t}` } });
    expect(r.status).toBe(101);
    expect(r.headers.get("Sec-WebSocket-Protocol")).toBe("quiet");
    r.webSocket!.accept();
    r.webSocket!.close();
    const no = await SELF.fetch(`${BASE}/v1/libraries/${lib}/live?protocol=1`, { headers: { Upgrade: "websocket", "Sec-WebSocket-Protocol": "quiet, bearer.qs_aaaaaaaaaaaaaaaaaaaaaaaa" } });
    expect(no.status).toBe(401);
  });

  it("syncs end to end, the blobs in the Blobs object", async () => {
    const a = await token(KEY, "a"), b = await token(KEY, "b");
    const lib = await newLibrary(a);
    const big = new Uint8Array(3 * PIECE + 123).map((_, i) => (i * 7) % 251);
    const c1 = await commit(a, { "note.md": "hello", "pic.png": big }, null);
    const head = (await (await call(a, "POST", `/v1/libraries/${lib}/head`, { expect: null, commit: c1 })).json()) as Head;
    expect(head.commit).toBe(c1);
    // The other device pulls it: /changes inlines the small file, the big one is read whole.
    const r = await call(b, "POST", `/v1/libraries/${lib}/changes`, { from: null });
    const [ch, objs] = decodeFramed<Changes>(new Uint8Array(await r.arrayBuffer()));
    expect(ch.head.commit).toBe(c1);
    expect(ch.changes!.map((c) => c.path).sort()).toEqual(["note.md", "pic.png"]);
    expect(objs.some(([, k, x]) => k === "blob" && new TextDecoder().decode(x) === "hello")).toBe(true);
    const sha = await objectSha("blob", big);
    const got = new Uint8Array(await (await call(b, "GET", `/v1/objects/${sha}`, undefined, { [P.headers.object]: "blob" })).arrayBuffer());
    expect(got).toEqual(big);
    // A push in one request.
    const blob = enc.encode("edited on b");
    const items: Item[] = [{ name: "note.md", kind: "file", sha: await objectSha("blob", blob), size: blob.length }];
    const tr = encodeTree(items), trSha = await objectSha("tree", tr);
    const cm = encodeCommit({ v: 1, tree: trSha, parent: c1, device: "b", device_name: "b", time: 2, message: "m", enc: "none", format: 6, app: "test" });
    const cmSha = await objectSha("commit", cm);
    const push = await call(b, "POST", `/v1/libraries/${lib}/commit`, encodeFramed({ expect: c1, commit: cmSha }, [[items[0].sha, "blob", blob], [trSha, "tree", tr], [cmSha, "commit", cm]]));
    expect(push.status).toBe(200);
    expect(((await push.json()) as Head).commit).toBe(cmSha);
    // Nothing went to R2: there is none. Small contents live in the account's SQLite, the big one here.
    const used: number = await (runInDurableObject as any)(E.BLOBS.get(E.BLOBS.idFromName("blobs")), (o: any) => o.stored());
    expect(used).toBeGreaterThanOrEqual(big.length);
  });

  it("follows the devices on end-to-end encryption (opt-in), its keys in its own D1", async () => {
    expect(((await (await call(null, "GET", "/v1/status")).json()) as Status).e2ee).toBe("opt-in");
    const t = await token(KEY, "e2ee"), v2 = { [P.headers.protocol]: String(P.protocol) };
    expect((await call(t, "POST", "/v1/keys/log", { seq: 1, body: "genesis" }, v2)).status).toBe(200);
    expect(await (await call(t, "GET", "/v1/keys/log", undefined, v2)).json()).toMatchObject({ records: [{ seq: 1, body: "genesis" }] });
    const r = await call(t, "POST", "/v1/libraries", { name: "ignored", format: 6, enc: "x1", meta: "c2VhbGVkIG1ldGE=", keys: [{ epoch: 1, box: "d3JhcHBlZA==" }] }, v2);
    expect(r.status).toBe(201);
    expect(await r.json()).toMatchObject({ name: "", enc: "x1" });
  });

  it("stands in for R2: ranges, lists, deletes, multipart", async () => {
    const bucket = doBucket(E.BLOBS);
    const b = new Uint8Array(2 * PIECE + 10).map((_, i) => i % 256);
    await bucket.put("t/a", b);
    await bucket.put("t/b", enc.encode("bee"));
    await bucket.put("u/c", enc.encode("sea"));
    const part = await bucket.get("t/a", { range: { offset: PIECE - 5, length: 20 } });
    expect(new Uint8Array(await part!.arrayBuffer())).toEqual(b.subarray(PIECE - 5, PIECE + 15));
    expect((await bucket.get("t/a"))!.size).toBe(b.length);
    expect(await bucket.get("t/none")).toBeNull();
    const l1 = await bucket.list({ prefix: "t/", limit: 1 });
    expect(l1.objects.map((o) => o.key)).toEqual(["t/a"]);
    expect(l1.truncated).toBe(true);
    expect((await bucket.list({ prefix: "t/", limit: 10 })).objects.map((o) => o.key)).toEqual(["t/a", "t/b"]);
    await bucket.delete(["t/a", "t/b"]);
    expect((await bucket.list({ prefix: "t/" })).objects).toEqual([]);
    expect(await (await bucket.get("u/c"))!.text()).toBe("sea");
    const up = await bucket.createMultipartUpload("x/zip");
    const p1 = new Uint8Array(PIECE + 3).fill(1), p2 = enc.encode("end");
    const r1 = await up.uploadPart(1, p1);
    const r2 = await bucket.resumeMultipartUpload("x/zip", up.uploadId).uploadPart(2, p2);
    await up.complete([r1, r2]);
    const all = new Uint8Array(await (await bucket.get("x/zip"))!.arrayBuffer());
    expect(all.length).toBe(p1.length + 3);
    expect(new TextDecoder().decode(all.subarray(p1.length))).toBe("end");
    const gone = await bucket.createMultipartUpload("x/never");
    await gone.uploadPart(1, p2);
    await gone.abort();
    expect(await bucket.get("x/never")).toBeNull();
  });

  it("exports through the Blobs object", async () => {
    const t = await token();
    const lib = await newLibrary(t, "Notes");
    const c = await commit(t, { "a.md": "alpha" }, null);
    await call(t, "POST", `/v1/libraries/${lib}/head`, { expect: null, commit: c });
    const x = await call(t, "POST", "/v1/me/export", {});
    expect(x.status).toBe(202);
    const { drain, noJob, readZip } = await import("./helpers");
    await drain("u_owner", noJob("export"));
    const ex = ((await (await call(t, "GET", "/v1/me/export")).json()) as any).exports[0];
    expect(ex.status).toBe("ready");
    const s = ((await (await call(t, "GET", `/v1/me/export/${ex.id}`)).json()) as any);
    expect(s.url.startsWith(`${BASE}/v1/exports/`)).toBe(true);
    const zip = new Uint8Array(await (await SELF.fetch(s.url)).arrayBuffer());
    const files = readZip(zip);
    expect(new TextDecoder().decode([...files.entries()].find(([n]) => n.endsWith("a.md"))![1])).toBe("alpha");
    void put;
  });

  it("puts every object in the chosen region, and only when one is chosen", () => {
    const seen: any[] = [];
    const ns = () => ({ idFromName: (n: string) => n, get: (id: string, o?: any) => (seen.push([id, o]), {}) });
    const e: any = withObjects({ LOCATION_HINT: "weur", ACCOUNT: ns(), LIBRARY: ns(), LIMITER: ns() } as any);
    e.ACCOUNT.get(e.ACCOUNT.idFromName("u"));
    e.LIBRARY.get("l", { locationHint: "enam" });
    withObjects(e).LIMITER.get("x" as any);
    expect(seen).toEqual([["u", { locationHint: "weur" }], ["l", { locationHint: "enam" }], ["x", { locationHint: "weur" }]]);
    // Quiet's own service: no hint, the namespaces as they are.
    const plain: any = { ACCOUNT: ns() };
    const a = plain.ACCOUNT;
    withObjects(plain);
    expect(plain.ACCOUNT).toBe(a);
  });
});
