// The pre-launch security review (docs/design/cloud-security-review.md): what it found,
// kept from coming back.
import { SELF, runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { P } from "../shared/api";
import { describe, expect, it } from "vitest";
import { internalApi } from "../api/src/ops";
import api from "../api/src/index";
import web, { type Env as WebEnv } from "../web/src/index";
import { E, call, eventually, newLibrary, put, signIn } from "./helpers";

const WEB = "http://localhost:8788"; // PUBLIC_WEB in dev
const SECRET = "s".repeat(40);

function webEnv(over: Partial<WebEnv> = {}): WebEnv {
  return { ENVIRONMENT: "dev", API: "http://localhost:8787", DB: E.DB, INTERNAL: internalApi(E), GOOGLE_WEB_CLIENT_ID: "", API_WORKER: { fetch: (r: Request) => SELF.fetch(r) }, ASSETS: { fetch: async () => new Response("", { status: 404 }) }, ...over } as WebEnv;
}

async function webSignIn(email: string): Promise<string> {
  const r = await web.fetch(new Request(`${WEB}/auth/test`, { method: "POST", headers: { Origin: WEB, "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ id_token: `dev:${email}` }), redirect: "manual" }), webEnv());
  return r.headers.get("Set-Cookie")!.split(";")[0];
}

const ctx = () => ({ waitUntil() {}, passThroughOnException() {}, props: {} }) as unknown as ExecutionContext;
const signInAs = (env: any, token: string) => api.fetch(new Request("https://api.test/v1/auth/google", { method: "POST", headers: { "Quiet-Protocol": "1", "Content-Type": "application/json" }, body: JSON.stringify({ id_token: token, platform: "cli" }) }), env, ctx());

describe("security review", () => {
  it("has none of a self-hosted server's ways in on Quiet's own service", async () => {
    const st = (await (await call(null, "GET", "/v1/status")).json()) as any;
    expect(st.mode).toBeUndefined();
    expect(st.server).toBeUndefined();
    // Pairing with a key, making a code or a new key: not here, whatever is sent.
    const pair = await call(null, "POST", "/v1/auth/pair", { secret: "qk_test_key_for_the_tests_only_000000", device_id: "d", device_name: "Mac", platform: "macos" });
    expect(pair.status).toBe(401);
    const token = await signIn("not-self@example.com");
    for (const path of ["/v1/pair", "/v1/selfhost/key"]) expect((await call(token, "POST", path)).status).toBe(404);
    // No pages, no cross-origin answers.
    for (const path of ["/", "/pair"]) expect((await SELF.fetch(`https://api.test${path}`)).headers.get("Content-Type") ?? "").not.toContain("text/html");
    const pre = await SELF.fetch("https://api.test/v1/status", { method: "OPTIONS", headers: { Origin: "https://app.quiet.md", "Access-Control-Request-Method": "GET" } });
    expect(pre.headers.get("Access-Control-Allow-Origin")).toBeNull();
  });

  it("takes the test sign-in only in staging and dev, never in prod or an environment without a name", async () => {
    for (const ENVIRONMENT of ["prod", "", "production", "Staging"]) {
      const r = await signInAs({ ...E, ENVIRONMENT, DEV_AUTH: undefined, TEST_AUTH_SECRET: SECRET, GOOGLE_CLIENT_IDS: "x" }, `test:${SECRET}:t@example.com`);
      expect(r.status, ENVIRONMENT).toBe(401);
    }
    expect((await signInAs({ ...E, ENVIRONMENT: "staging", DEV_AUTH: undefined, TEST_AUTH_SECRET: SECRET }, `test:${SECRET}:t@example.com`)).status).toBe(200);
    // The web Worker's /auth/test is not a route in prod at all.
    for (const ENVIRONMENT of ["prod", ""]) {
      const r = await web.fetch(new Request(`${WEB}/auth/test`, { method: "POST", headers: { Origin: WEB, "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ id_token: `test:${SECRET}:t@example.com` }), redirect: "manual" }), webEnv({ ENVIRONMENT }));
      expect(r.headers.get("Set-Cookie") ?? "", ENVIRONMENT).not.toContain("quiet_session=qs_");
      expect(r.status, ENVIRONMENT).toBe(404);
    }
  });

  it("refuses the cookie on a request another site started (a link, a form), even a read", async () => {
    const cookie = await webSignIn("csrf@example.com");
    const v1 = (path: string, h: Record<string, string>, method = "GET") => SELF.fetch(`${WEB}${path}`, { method, headers: { Cookie: cookie, ...h } });
    // The page's own reads: same-origin, no Origin header.
    expect((await v1("/v1/me", { "Quiet-Protocol": "1", "Sec-Fetch-Site": "same-origin" })).status).toBe(200);
    // A link from another site: the protocol only in the query, no Origin, cross-site.
    expect((await v1("/v1/me?protocol=1", { "Sec-Fetch-Site": "cross-site", "Sec-Fetch-Mode": "navigate" })).status).toBe(426);
    // Even with the header (not something a link can send), a cross-site or same-site read is refused.
    expect((await v1("/v1/me", { "Quiet-Protocol": "1", "Sec-Fetch-Site": "cross-site" })).status).toBe(401);
    expect((await v1("/v1/me", { "Quiet-Protocol": "1", "Sec-Fetch-Site": "same-site" })).status).toBe(401);
    // A same-site form POST (no Origin) is refused.
    expect((await v1("/v1/libraries", { "Quiet-Protocol": "1", "Sec-Fetch-Site": "same-site", "Content-Type": "text/plain" }, "POST")).status).toBe(401);
  });

  it("doesn't delete the account with the web cookie alone (the account page wants a recent sign-in)", async () => {
    const email = "nodelete@example.com";
    const cookie = await webSignIn(email);
    const r = await SELF.fetch(`${WEB}/v1/me`, { method: "DELETE", headers: { Cookie: cookie, Origin: WEB, "Quiet-Protocol": "1", "Content-Type": "application/json" }, body: JSON.stringify({ confirm: email }) });
    expect(r.status).toBe(403);
    expect((await SELF.fetch(`${WEB}/v1/me`, { headers: { Cookie: cookie, "Quiet-Protocol": "1" } })).status).toBe(200);
  });

  it("serves every answer as data: not sniffed, not run as a page under the site's origin", async () => {
    const t = await signIn("headers@example.com");
    const sha = await put(t, "blob", new TextEncoder().encode("<script>alert(1)</script>"));
    for (const r of [await call(t, "GET", `/v1/objects/${sha}`), await call(t, "GET", "/v1/me"), await call(null, "GET", "/v1/status"), await call(t, "GET", "/v1/nowhere")]) {
      expect(r.headers.get("X-Content-Type-Options")).toBe("nosniff");
      expect(r.headers.get("Content-Security-Policy")).toContain("sandbox");
    }
  });

  it("leaves nothing of the account in the browser after signing out", async () => {
    const cookie = await webSignIn("signout@example.com");
    const r = await web.fetch(new Request(`${WEB}/auth/sign-out`, { method: "POST", headers: { Cookie: cookie, Origin: WEB }, redirect: "manual" }), webEnv());
    expect(r.status).toBe(303);
    expect(r.headers.get("Clear-Site-Data")).toBe('"cache", "storage"');
    expect((await SELF.fetch(`${WEB}/v1/me`, { headers: { Cookie: cookie, "Quiet-Protocol": "1" } })).status).toBe(401);
  });

  it("signs the web client out without Clear-Site-Data once it has cleared the browser itself", async () => {
    const cookie = await webSignIn("signout-fast@example.com");
    const r = await web.fetch(new Request(`${WEB}/auth/sign-out`, { method: "POST", headers: { Cookie: cookie, Origin: WEB, "Quiet-Cleared": "1" }, redirect: "manual" }), webEnv());
    expect(r.status).toBe(303);
    expect(r.headers.get("Clear-Site-Data")).toBeNull();
    expect(r.headers.get("Set-Cookie")).toContain("Max-Age=0");
    expect((await SELF.fetch(`${WEB}/v1/me`, { headers: { Cookie: cookie, "Quiet-Protocol": "1" } })).status).toBe(401);
  });

  it("keeps one account out of another's libraries and objects", async () => {
    const a = await signIn("tenant-a@example.com"), b = await signIn("tenant-b@example.com");
    const lib = await newLibrary(a, "A's");
    const sha = await put(a, "blob", new TextEncoder().encode("A's secret"));
    expect((await call(b, "GET", `/v1/objects/${sha}`)).status).toBe(404);
    expect((await call(b, "GET", `/v1/objects/${sha}`, undefined, { "Quiet-Object": "blob" })).status).toBe(404);
    for (const [m, p] of [["GET", ""], ["GET", "/head"], ["GET", "/log"], ["POST", "/history"], ["PATCH", ""], ["DELETE", ""], ["POST", "/changes"], ["POST", "/restore"], ["GET", "/live"]] as const)
      expect((await call(b, m, `/v1/libraries/${lib}${p}`, m === "GET" || m === "DELETE" ? undefined : { name: "x", from: null, commit: sha, path: "a.md" })).status, `${m} ${p}`).toBe(404);
    expect((await call(b, "POST", `/v1/libraries/${lib}/undelete`)).status).toBe(404);
  });
});

describe("logs", () => {
  it("asks for a file's history with the path in the body, never in the address", async () => {
    const t = await signIn("history-body@example.com");
    const lib = await newLibrary(t, "H");
    const r = await call(t, "POST", `/v1/libraries/${lib}/history`, { path: "工作/周报.xml" });
    expect(r.status).toBe(200);
    expect(await r.json()).toEqual({ versions: [] });
    expect((await call(t, "POST", `/v1/libraries/${lib}/history`, {})).status).toBe(400);
    // The old address is gone, so no client can keep putting names in it.
    expect((await call(t, "GET", `/v1/libraries/${lib}/history?path=a.md`)).status).toBe(404);
  });
});

describe("sign-in per address", () => {
  const fromIp = (ip: string, email: string) => SELF.fetch("https://api.test/v1/auth/google", { method: "POST", headers: { "Quiet-Protocol": "1", "Content-Type": "application/json", "CF-Connecting-IP": ip }, body: JSON.stringify({ id_token: `dev:${email}`, platform: "cli" }) });

  it(`takes ${P.auth_per_ip_per_minute} sign-ins a minute from one address, counting failures, and others go on`, async () => {
    for (let i = 0; i < P.auth_per_ip_per_minute - 1; i++) expect((await fromIp("203.0.113.7", `ip${i}@example.com`)).status, String(i)).toBe(200);
    // A failed attempt counts too.
    expect((await SELF.fetch("https://api.test/v1/auth/google", { method: "POST", headers: { "Quiet-Protocol": "1", "Content-Type": "application/json", "CF-Connecting-IP": "203.0.113.7" }, body: JSON.stringify({ id_token: "not a token" }) })).status).toBe(401);
    const r = await fromIp("203.0.113.7", "one-more@example.com");
    expect(r.status).toBe(429);
    expect(r.headers.get("Retry-After")).toBe("60");
    expect((await fromIp("198.51.100.9", "elsewhere@example.com")).status).toBe(200);
    // The audit keeps the address's hash, never the address.
    const row = await E.DB.prepare("SELECT a.ip_hash FROM audit a JOIN users u ON u.id = a.user_id WHERE u.email = 'elsewhere@example.com'").first();
    expect(row.ip_hash).toMatch(/^[0-9a-f]{32}$/);
    expect(JSON.stringify(row)).not.toContain("198.51.100.9");
  });

  it("counts the web's sign-ins by the browser's address too, and says so on the start page", async () => {
    const api = internalApi(E);
    for (let i = 0; i < P.auth_per_ip_per_minute; i++) expect((await api.signIn(`dev:webip${i}@example.com`, null, "Chrome", "192.0.2.44")).ok, String(i)).toBe(true);
    const env = webEnv({ INTERNAL: api });
    const r = await web.fetch(new Request(`${WEB}/auth/test`, { method: "POST", headers: { Origin: WEB, "CF-Connecting-IP": "192.0.2.44", "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ id_token: "dev:webip-last@example.com" }), redirect: "manual" }), env);
    expect(r.headers.get("Location")).toBe("/?error=rate_limited");
    expect(await (await web.fetch(new Request(`${WEB}/?error=rate_limited`), env)).text()).toContain("Too many sign-ins from this network");
  });

  it("forgets an address two minutes after its last sign-in", async () => {
    await fromIp("203.0.113.99", "forget@example.com");
    const { ipHash } = await import("../api/src/limiter");
    const stub: DurableObjectStub = E.LIMITER.get(E.LIMITER.idFromName(`sign-in:${await ipHash("203.0.113.99")}`));
    expect(await runInDurableObject(stub, async (_o: unknown, s: DurableObjectState) => (await s.storage.list()).size as number)).toBe(1);
    expect(await runDurableObjectAlarm(stub)).toBe(true);
    expect(await runInDurableObject(stub, async (_o: unknown, s: DurableObjectState) => (await s.storage.list()).size as number)).toBe(0);
  });
});

describe("closed beta", () => {
  // staging and prod: no SIGNUP, so only the list's people make accounts.
  const closed = { ...E, SIGNUP: undefined };
  const signUp = (email: string, env: any = closed) => api.fetch(new Request("https://api.test/v1/auth/google", { method: "POST", headers: { "Quiet-Protocol": "1", "Content-Type": "application/json" }, body: JSON.stringify({ id_token: `dev:${email}`, platform: "macos" }) }), env, ctx());
  const allow = (entry: string) => E.DB.prepare("INSERT OR IGNORE INTO allowlist (entry, note, added_at) VALUES (?, '', ?)").bind(entry, Date.now()).run();

  it("makes an account only for an email or a domain on the list, and says why not in the same words everywhere", async () => {
    let r = await signUp("stranger@example.org");
    expect(r.status).toBe(403);
    expect(await r.json()).toEqual({ error: { code: "closed_beta", message: "Quiet sync is in a closed beta, and this Google account isn't on the list yet." } });
    expect(await E.DB.prepare("SELECT 1 FROM users WHERE email = 'stranger@example.org'").first()).toBeNull();
    await allow("friend@example.org");
    expect((await signUp("Friend@Example.org")).status).toBe(200);
    await allow("@beta.example");
    expect((await signUp("anyone@beta.example")).status).toBe(200);
    expect((await signUp("anyone@notbeta.example")).status).toBe(403);
  });

  it("keeps existing accounts working when they leave the list", async () => {
    await allow("leaving@example.org");
    expect((await signUp("leaving@example.org")).status).toBe(200);
    await E.DB.prepare("DELETE FROM allowlist WHERE entry = 'leaving@example.org'").run();
    expect((await signUp("leaving@example.org")).status).toBe(200);
  });

  it("shows the web a closed-beta page, with another account to try", async () => {
    const env = webEnv({ INTERNAL: internalApi(closed), GOOGLE_WEB_CLIENT_ID: "id", GOOGLE_WEB_CLIENT_SECRET: "s" });
    const r = await web.fetch(new Request(`${WEB}/auth/test`, { method: "POST", headers: { Origin: WEB, "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ id_token: "dev:web-stranger@example.org" }), redirect: "manual" }), env);
    expect(r.headers.get("Location")).toBe("/?error=closed_beta");
    const html = await (await web.fetch(new Request(`${WEB}/?error=closed_beta`), env)).text();
    expect(html).toContain("Quiet sync is in a closed beta");
    expect(html).toContain("this account isn&#39;t on the list yet.");
    expect(html).toContain('href="/auth/google"');
  });
});

describe("sessions per device", () => {
  const live = async (t: string, lib: string) => {
    const ws = (await call(t, "GET", `/v1/libraries/${lib}/live`, undefined, { Upgrade: "websocket" })).webSocket!;
    const st = { closed: 0, heads: 0 };
    ws.addEventListener("message", () => { st.heads++; });
    ws.addEventListener("close", (e) => { st.closed = e.code; });
    ws.accept();
    await eventually(async () => st.heads, (n) => n > 0);
    return { ws, st };
  };

  it("lists where the account is signed in and signs one device out, closing its live feed", async () => {
    const email = "devices@example.com";
    const mac = await signIn(email), laptop = await signIn(email);
    const lib = await newLibrary(mac);
    const [m, l] = [await live(mac, lib), await live(laptop, lib)];
    const list = (await (await call(mac, "GET", "/v1/sessions")).json() as any).sessions as any[];
    expect(list.length).toBe(2);
    expect(list.filter((s) => s.current).length).toBe(1);
    for (const s of list) { expect(s.id).toMatch(/^[0-9a-f]{16}$/); expect(JSON.stringify(s)).not.toContain("qs_"); }
    const other = list.find((s) => !s.current)!;
    // Same device id, other session: only the laptop's sign-in ends.
    const r = await call(mac, "DELETE", `/v1/sessions/${other.id}`);
    expect(await r.json()).toEqual({ revoked: 1, current: false });
    expect((await call(laptop, "GET", "/v1/me")).status).toBe(401);
    expect((await call(mac, "GET", "/v1/me")).status).toBe(200);
    await eventually(async () => l.st.closed, (c) => c === 4401);
    expect(m.st.closed).toBe(0);
    expect((await call(mac, "DELETE", `/v1/sessions/${other.id}`)).status).toBe(404);
    expect((await call(mac, "DELETE", "/v1/sessions/not-an-id")).status).toBe(404);
    m.ws.close();
  });

  it("signs out the device removed from end-to-end encryption, by its id on the device list", async () => {
    const email = "remove-device@example.com";
    const as = async (device_id: string) => ((await (await call(null, "POST", "/v1/auth/google", { id_token: `dev:${email}`, device_id, device_name: device_id, platform: "macos" })).json()) as any).token as string;
    const mac = await as("mac-0001-aaaa"), pc = await as("pc-0002-bbbb"), pc2 = await as("pc-0002-bbbb"), other = await as("pc-0002-bbbbbb");
    // Let in again after a removal, it is on the list as `<id>-<suffix>`: its sessions end all the same.
    const r = await call(mac, "DELETE", "/v1/sessions?device=pc-0002-bbbb-1a2b3c4d");
    expect(await r.json()).toEqual({ revoked: 2, current: false });
    for (const t of [pc, pc2]) expect((await call(t, "GET", "/v1/me")).status).toBe(401);
    for (const t of [mac, other]) expect((await call(t, "GET", "/v1/me")).status).toBe(200);
    expect(await (await call(mac, "DELETE", "/v1/sessions?device=pc-0002-bbbb")).json()).toEqual({ revoked: 0, current: false });
    expect((await call(mac, "DELETE", "/v1/sessions?device=mac-0001-aaaa")).status).toBe(400);
    expect((await call(mac, "DELETE", "/v1/sessions?device=%27%20OR%201")).status).toBe(400);
  });

  it("moves a device's last use on as it syncs, not once an hour", async () => {
    const cli = await signIn("last-seen@example.com");
    const lib = await newLibrary(cli);
    const user = "(SELECT id FROM users WHERE email = 'last-seen@example.com')";
    const seen = async () => (await E.DB.prepare(`SELECT last_seen FROM sessions WHERE user_id = ${user}`).first<any>()).last_seen as number;
    // Two minutes since it was last seen: the next request (a sync's) says so.
    await E.DB.prepare(`UPDATE sessions SET last_seen = last_seen - 120000 WHERE user_id = ${user}`).run();
    expect(Date.now() - await seen()).toBeGreaterThan(110_000);
    expect((await call(cli, "GET", `/v1/libraries/${lib}/head`)).status).toBe(200);
    await eventually(seen, (t) => Date.now() - t < 30_000);
    // And the device list shows it.
    const listed = ((await (await call(cli, "GET", "/v1/sessions")).json() as any).sessions as any[])[0].last_seen as number;
    expect(Date.now() - listed).toBeLessThan(30_000);
  });

  it("doesn't let another account end a session it knows the id of", async () => {
    const mine = await signIn("victim-dev@example.com"), theirs = await signIn("other-dev@example.com");
    const id = ((await (await call(mine, "GET", "/v1/sessions")).json() as any).sessions as any[])[0].id;
    expect((await call(theirs, "DELETE", `/v1/sessions/${id}`)).status).toBe(404);
    expect((await call(mine, "GET", "/v1/me")).status).toBe(200);
  });

  it("signs out everywhere, this device too, and signing out closes the feed", async () => {
    const email = "everywhere@example.com";
    const a = await signIn(email), b = await signIn(email), c = await signIn(email);
    const lib = await newLibrary(a);
    const fc = await live(c, lib);
    expect((await call(c, "POST", "/v1/auth/logout")).status).toBe(200);
    await eventually(async () => fc.st.closed, (x) => x === 4401);
    expect(await (await call(a, "DELETE", "/v1/sessions")).json()).toEqual({ revoked: 2, current: true });
    for (const t of [a, b]) expect((await call(t, "GET", "/v1/me")).status).toBe(401);
  });

  it("lists the devices to the web client, signs one out, and signing out everywhere clears this browser", async () => {
    const email = "webdevices@example.com";
    const app = await signIn(email);
    const cookie = await webSignIn(email);
    const v1 = (method: string, path: string, origin = WEB) => SELF.fetch(`${WEB}${path}`, { method, headers: { Cookie: cookie, Origin: origin, "Quiet-Protocol": "1" } });
    const list = (await (await v1("GET", "/v1/sessions")).json() as any).sessions as any[];
    expect(list.length).toBe(2);
    expect(list.filter((s) => s.current).length).toBe(1);
    // Not this browser: the app is signed out, this browser isn't.
    const appId = list.find((s) => !s.current).id;
    expect((await v1("DELETE", `/v1/sessions/${appId}`)).status).toBe(200);
    expect((await call(app, "GET", "/v1/me")).status).toBe(401);
    expect((await v1("GET", "/v1/me")).status).toBe(200);
    // From another site: the cookie isn't taken, nothing ended.
    expect((await v1("DELETE", "/v1/sessions", "https://evil.example")).status).toBe(401);
    const forged = await web.fetch(new Request(`${WEB}/settings/account/delete`, { method: "POST", headers: { Cookie: cookie, Origin: "https://evil.example", "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ confirm: email }), redirect: "manual" }), webEnv());
    expect(forged.status).toBe(403);
    expect((await v1("GET", "/v1/me")).status).toBe(200);
    // Everywhere: every session ends, then this browser signs out and its copies go.
    expect(await (await v1("DELETE", "/v1/sessions")).json()).toEqual({ revoked: 1, current: true });
    const out = await web.fetch(new Request(`${WEB}/auth/sign-out`, { method: "POST", headers: { Cookie: cookie, Origin: WEB }, redirect: "manual" }), webEnv());
    expect(out.headers.get("Set-Cookie")).toContain("Max-Age=0");
    expect((await SELF.fetch(`${WEB}/v1/me`, { headers: { Cookie: cookie, "Quiet-Protocol": "1" } })).status).toBe(401);
  });
});
