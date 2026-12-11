// The web Worker's pages and sign-in, with its service binding to the api
// Worker standing in as the same functions over this test's bindings.
import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { internalApi } from "../api/src/ops";
import web, { type Env as WebEnv } from "../web/src/index";
import { E, call, commit, eventually, move, newLibrary, signIn, userOf } from "./helpers";

const SITE = "https://app.test";

function webEnv(over: Partial<WebEnv> = {}): WebEnv {
  return { ENVIRONMENT: "dev", API: "http://localhost:8787", DB: E.DB, INTERNAL: internalApi(E), GOOGLE_WEB_CLIENT_ID: "", API_WORKER: { fetch: (r: Request) => SELF.fetch(r) }, ASSETS: assets(), ...over } as WebEnv;
}

/** public/ as Workers static assets would serve it (web/build-cloud.sh). */
function assets(files: Record<string, string> = { "/index.html": "<!doctype html><title>Quiet</title>", "/a/quiet_md.0123.js": "export default 1", "/z/quiet_md_bg.0123.wasm.br": "br", "/z/assets-late.0123.bin.br": "br" }) {
  return { fetch: async (r: Request) => {
    const f = files[new URL(r.url).pathname];
    if (f === undefined) return new Response("not found", { status: 404 });
    const etag = `"${f.length}"`;
    return r.headers.get("If-None-Match") === etag ? new Response(null, { status: 304, headers: { ETag: etag } }) : new Response(f, { headers: { "Content-Type": "text/plain", ETag: etag } });
  } };
}

async function get(path: string, cookie?: string, env = webEnv()) {
  return web.fetch(new Request(`${SITE}${path}`, { headers: cookie ? { Cookie: cookie } : {}, redirect: "manual" }), env);
}

async function post(path: string, form: Record<string, string>, cookie?: string, origin: string | null = SITE, env = webEnv()) {
  const headers: Record<string, string> = { "Content-Type": "application/x-www-form-urlencoded" };
  if (cookie) headers.Cookie = cookie;
  if (origin) headers.Origin = origin;
  return web.fetch(new Request(`${SITE}${path}`, { method: "POST", headers, body: new URLSearchParams(form), redirect: "manual" }), env);
}

/** The api as the web client calls it, with this cookie. */
const call2 = (path: string, cookie: string) => SELF.fetch(`http://localhost:8788${path}`, { headers: { Cookie: cookie, "Quiet-Protocol": "1" } });

/** Signs in through the test route; returns the session cookie. */
async function webSignIn(email: string): Promise<string> {
  const r = await post("/auth/test", { id_token: `dev:${email}`, next: "/?settings=sync" });
  expect(r.status).toBe(303);
  expect(r.headers.get("Location")).toBe("/?settings=sync");
  const c = r.headers.get("Set-Cookie")!;
  expect(c).toMatch(/^__Host-quiet_session=qs_[a-z2-7]+; Path=\/; Max-Age=2592000; HttpOnly; Secure; SameSite=Lax$/);
  return c.split(";")[0];
}

describe("web", () => {
  it("serves the public pages with a strict policy", async () => {
    for (const p of ["/?next=%2F", "/privacy", "/terms", "/status", "/signed-in", "/auth/desktop-done"]) {
      const r = await get(p);
      expect(r.status, p).toBe(200);
      expect(r.headers.get("Content-Security-Policy"), p).toContain("default-src 'none'");
      expect(r.headers.get("Content-Security-Policy"), p).not.toContain("script-src");
      expect(r.headers.get("X-Frame-Options")).toBe("DENY");
      const html = await r.text();
      expect(html).not.toContain("<script");
      expect(html).toContain('name="viewport"');
    }
    expect(await (await get("/status")).text()).toContain("Everything is working");
    expect(await (await get("/auth/desktop-done")).text()).toContain("You're signed in");
    const err = await (await get("/auth/desktop-done?error=%3Cscript%3Ealert(1)%3C/script%3E")).text();
    expect(err).toContain("Sign-in didn't finish");
    expect(err).not.toContain("alert(1)");
    expect((await get("/nope")).status).toBe(404);
  });

  it("says so while Google sign-in isn't set up, and starts it with PKCE once it is", async () => {
    expect(await (await get("/?next=%2Fsettings%2Faccount")).text()).toContain("available yet");
    let r = await get("/auth/google");
    expect(r.status).toBe(303);
    expect(r.headers.get("Location")).toBe("/?error=not_configured");
    const env = webEnv({ GOOGLE_WEB_CLIENT_ID: "web-client.apps.googleusercontent.com", GOOGLE_WEB_CLIENT_SECRET: "s" });
    expect(await (await get("/?next=%2F", undefined, env)).text()).toContain('href="/auth/google?next=%2F"');
    r = await get("/auth/google?next=/settings/account", undefined, env);
    expect(r.status).toBe(302);
    const to = new URL(r.headers.get("Location")!);
    expect(to.origin + to.pathname).toBe("https://accounts.google.com/o/oauth2/v2/auth");
    expect(Object.fromEntries(to.searchParams)).toMatchObject({ client_id: "web-client.apps.googleusercontent.com", redirect_uri: `${SITE}/auth/google/callback`, response_type: "code", scope: "openid email profile", code_challenge_method: "S256" });
    for (const k of ["state", "nonce", "code_challenge"]) expect(to.searchParams.get(k)!.length).toBeGreaterThanOrEqual(43);
    const c = r.headers.get("Set-Cookie")!;
    expect(c).toMatch(/^__Host-quiet_oauth=[\w.-]+; Path=\/; Max-Age=600; HttpOnly; Secure; SameSite=Lax$/);
    const [state] = c.split(";")[0].split("=")[1].split(".");
    expect(state).toBe(to.searchParams.get("state"));
    // A callback whose state isn't this browser's.
    r = await get(`/auth/google/callback?code=x&state=forged`, c.split(";")[0], env);
    expect(r.headers.get("Location")).toBe("/?error=state");
    r = await get(`/auth/google/callback?error=access_denied`, c.split(";")[0], env);
    expect(r.headers.get("Location")).toBe("/?error=cancelled");
    // Somewhere else after signing in: never.
    r = await get("/auth/google?next=//evil.example/x", undefined, env);
    expect(new URL(r.headers.get("Location")!).searchParams.get("state")).toBeTruthy();
    const next = atob(r.headers.get("Set-Cookie")!.split(";")[0].split(".")[3].replace(/-/g, "+").replace(/_/g, "/"));
    expect(next).toBe("/");
  });

  it("refuses changes from other sites", async () => {
    const cookie = await webSignIn("origin@example.com");
    for (const origin of [null, "https://evil.example"]) {
      expect((await post("/settings/account/delete", { confirm: "origin@example.com" }, cookie, origin)).status).toBe(403);
      expect((await post("/auth/test", { id_token: "dev:x@example.com" }, undefined, origin)).status).toBe(403);
    }
    // A browser that sends no Origin but says it's the same site.
    const r = await web.fetch(new Request(`${SITE}/auth/sign-out`, { method: "POST", headers: { Cookie: cookie, "Sec-Fetch-Site": "same-origin" }, redirect: "manual" }), webEnv());
    expect(r.status).toBe(303);
  });

  it("keeps the browser's device id on its session, so removing that device signs it out", async () => {
    const email = "web-device@example.com";
    const cookie = await webSignIn(email);
    const device = "7ef17b17-c74a-4a49-9b25-0246275a8c7c";
    // A browser's requests name it and the tab (`<id>-<tab>`); removing the browser (its id) ends it.
    const r = await SELF.fetch("http://localhost:8788/v1/me", { headers: { Cookie: cookie, "Quiet-Protocol": "1", "Quiet-Device": `${device}-1a2b3c4d` } });
    expect(r.status).toBe(200);
    const row = async () => E.DB.prepare(`SELECT device_id FROM sessions WHERE user_id = (SELECT id FROM users WHERE email = '${email}')`).first<any>();
    await eventually(async () => (await row())?.device_id, (d) => d === `${device}-1a2b3c4d`);
    const app = await signIn(email);
    expect(await (await call(app, "DELETE", `/v1/sessions?device=${device}`)).json()).toEqual({ revoked: 1, current: false });
    expect((await call2("/v1/me", cookie)).status).toBe(401);
  });

  it("has no account page of its own: its addresses open Settings › Sync", async () => {
    const cookie = await webSignIn("webuser@example.com");
    for (const p of ["/settings/account", "/settings/account/", "/account", "/account/export/x/download"]) {
      for (const c of [cookie, undefined]) {
        const r = await get(p, c);
        expect(r.status, p).toBe(303);
        expect(r.headers.get("Location"), p).toBe("/?settings=sync");
      }
    }
    // What it used to do is the client's now (through /v1): gone here.
    for (const p of ["/settings/account/export", "/settings/account/libraries/l_x/delete", "/settings/account/sessions/all/sign-out"]) expect((await post(p, {}, cookie)).status, p).toBe(404);
  });

  it("deletes the account only with the email typed and a recent sign-in", async () => {
    const email = "webdelete@example.com";
    const cookie = await webSignIn(email);
    let r = await post("/settings/account/delete", { confirm: "wrong@example.com" }, cookie);
    expect(r.headers.get("Location")).toBe("/?settings=sync");
    // A sign-in older than ten minutes must be renewed first.
    const hash = [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(cookie.split("=")[1]))) ].map((b) => b.toString(16).padStart(2, "0")).join("");
    await E.DB.prepare("UPDATE sessions SET created_at = created_at - 3600000 WHERE token_hash = ?").bind(hash).run();
    r = await post("/settings/account/delete", { confirm: email }, cookie);
    expect(r.headers.get("Location")).toBe("/auth/google?next=%2F%3Fsettings%3Dsync");
    await E.DB.prepare("UPDATE sessions SET created_at = ? WHERE token_hash = ?").bind(Date.now(), hash).run();
    r = await post("/settings/account/delete", { confirm: email }, cookie);
    expect(r.headers.get("Location")).toBe("/settings/account/deleted");
    expect(r.headers.get("Set-Cookie")).toMatch(/^__Host-quiet_session=; Path=\/; Max-Age=0/);
    expect((await call2("/v1/me", cookie)).status).toBe(401);
    expect(await E.DB.prepare("SELECT deleted_at FROM users WHERE email = ?").bind(email).first()).not.toMatchObject({ deleted_at: null });
  });

  it("ends the browser's previous session when it signs in again over it", async () => {
    const first = await webSignIn("again@example.com");
    const r = await post("/auth/test", { id_token: "dev:again@example.com" }, first);
    const second = r.headers.get("Set-Cookie")!.split(";")[0];
    expect(second).not.toBe(first);
    expect((await call2("/v1/me", first)).status).toBe(401);
    expect((await call2("/v1/me", second)).status).toBe(200);
    const live = await E.DB.prepare("SELECT COUNT(*) AS n FROM sessions s JOIN users u ON u.id = s.user_id WHERE u.email = ? AND s.revoked_at IS NULL").bind("again@example.com").first() as { n: number } | null;
    expect(live!.n).toBe(1);
  });

  it("signs out", async () => {
    const cookie = await webSignIn("webout@example.com");
    expect((await call2("/v1/me", cookie)).status).toBe(200);
    const r = await post("/auth/sign-out", {}, cookie);
    expect(r.headers.get("Location")).toBe("/?msg=signed_out");
    expect((await call2("/v1/me", cookie)).status).toBe(401);
    // An app session's token isn't a web session.
    const app = await signIn("webout@example.com");
    expect((await call2("/v1/me", `__Host-quiet_session=${app}`)).status).toBe(401);
  });

  it("is the web client, signed in or not, under its own policy", async () => {
    // Addresses from before: the client's, the account page's.
    expect((await get("/app?library=x")).headers.get("Location")).toBe("/?library=x");
    expect((await get("/app/")).headers.get("Location")).toBe("/");
    // Signed out, the client too (it opens on this browser's folders); the start page is for a
    // sign-in another page asked for, or one that went wrong. Signing in comes back here.
    let r = await get("/");
    expect(r.status).toBe(200);
    expect(r.headers.get("X-Quiet-Shell")).toBe("1");
    expect(await (await get("/?next=%2Fsettings%2Faccount")).text()).toContain("Sign in with Google");
    expect(await (await get("/?error=cancelled")).text()).toContain("cancelled");
    // Without the client built, the start page.
    expect(await (await get("/", undefined, webEnv({ ASSETS: assets({}) as any }))).text()).toContain("Sign in with Google");
    expect((await post("/auth/test", { id_token: "dev:webnext@example.com", next: "/?library=l_x" })).headers.get("Location")).toBe("/?library=l_x");
    const cookie = await webSignIn("webapp@example.com");
    r = await get("/", cookie);
    expect(r.status).toBe(200);
    expect(await r.text()).toContain("<title>Quiet</title>");
    expect(r.headers.get("Content-Type")).toContain("text/html");
    expect(r.headers.get("Cache-Control")).toBe("no-store");
    const csp = r.headers.get("Content-Security-Policy")!;
    expect(csp).toContain("'wasm-unsafe-eval'");
    expect(csp).toContain("worker-src 'self'");
    expect(csp).toContain("connect-src 'self'");
    // A server of the person's own, across origins (cloud-self-host.md §1.3).
    expect(csp).toMatch(/connect-src [^;]*https: wss:/);
    // web/sw.js keeps it and knows it by this.
    expect(r.headers.get("X-Quiet-Shell")).toBe("1");
    // Its files in /a/ are the edge's (wrangler.jsonc: /a/* never reaches the Worker); the
    // Worker has those in /z/, kept as brotli, sent as they are, kept a year.
    expect((await get("/z/quiet_md.0123.js")).status).toBe(404);
    expect((await get("/z/nothing.0123.wasm")).status).toBe(404);
    expect((await get("/quiet_md.js")).status).toBe(404);
    expect((await get("/index.html")).status).toBe(404);
    // The site's own pages win.
    expect(await (await get("/privacy", cookie)).text()).toContain("Privacy policy");
    for (const [f, type] of [["/z/quiet_md_bg.0123.wasm", "application/wasm"], ["/z/assets-late.0123.bin", "application/octet-stream"]]) {
      const b = await get(f);
      expect(b.status, f).toBe(200);
      expect(b.headers.get("Content-Type")).toBe(type);
      expect(b.headers.get("Content-Encoding")).toBe("br");
      expect(b.headers.get("Cache-Control")).toBe("public, max-age=31536000, immutable");
      // Revalidated, not downloaded again.
      const etag = b.headers.get("ETag")!;
      expect(etag).toBeTruthy();
      const again = await web.fetch(new Request(`${SITE}${f}`, { headers: { "If-None-Match": etag } }), webEnv());
      expect(again.status).toBe(304);
    }
    // Not built into this deployment: says so instead of a blank page.
    const none = await get("/", cookie, webEnv({ ASSETS: assets({}) as any }));
    expect(none.status).toBe(503);
    expect(await none.text()).toContain("Settings › Sync");
  });
});

/** The api as the web client reaches it: app.quiet.md's /v1, passed on unchanged, the cookie with it. */
describe("web client session", () => {
  const WEB = "http://localhost:8788"; // PUBLIC_WEB in dev
  const v1 = (path: string, init: RequestInit & { headers?: Record<string, string> } = {}, base = WEB) => SELF.fetch(`${base}${path}`, init);

  it("takes the cookie only on the site's own address, from its own pages, for a web session", async () => {
    const email = "webclient@example.com";
    const cookie = await webSignIn(email);
    const t = await signIn(email);
    const lib = await newLibrary(t, "Shared");
    const P1 = { "Quiet-Protocol": "1" };
    // A read from the site: the account's libraries.
    let r = await v1("/v1/libraries", { headers: { ...P1, Cookie: cookie } });
    expect(r.status).toBe(200);
    expect(JSON.stringify(await r.json())).toContain(lib);
    // Through the web Worker's /v1, unchanged.
    r = await web.fetch(new Request(`${WEB}/v1/libraries`, { headers: { ...P1, Cookie: cookie } }), webEnv());
    expect(r.status).toBe(200);
    // Not on the api's own address.
    expect((await v1("/v1/libraries", { headers: { ...P1, Cookie: cookie } }, "https://api.test")).status).toBe(401);
    // A change needs the site as its Origin (or a same-origin fetch).
    const body = JSON.stringify({ name: "From the web", format: 1 });
    expect((await v1("/v1/libraries", { method: "POST", body, headers: { ...P1, Cookie: cookie, "Content-Type": "application/json" } })).status).toBe(401);
    expect((await v1("/v1/libraries", { method: "POST", body, headers: { ...P1, Cookie: cookie, "Content-Type": "application/json", Origin: "https://evil.test" } })).status).toBe(401);
    expect((await v1("/v1/libraries", { method: "GET", headers: { ...P1, Cookie: cookie, Origin: "https://evil.test" } })).status).toBe(401);
    r = await v1("/v1/libraries", { method: "POST", body, headers: { ...P1, Cookie: cookie, "Content-Type": "application/json", Origin: WEB } });
    expect(r.status).toBe(201);
    // An app session's token in the cookie isn't a web session.
    expect((await v1("/v1/libraries", { headers: { ...P1, Cookie: `__Host-quiet_session=${t}` } })).status).toBe(401);
    // Each browser is a device of its own; the protocol comes in the query only on a WebSocket (which can't set headers).
    r = await v1("/v1/me", { headers: { ...P1, Cookie: cookie, "Quiet-Device": "browser-abcdef12" } });
    expect(r.status).toBe(200);
    expect((await v1("/v1/me?protocol=1", { headers: { Cookie: cookie } })).status).toBe(426);
    expect((await v1("/v1/me", { headers: { Cookie: cookie } })).status).toBe(426);
  });
});


describe("web: signing in with email", () => {
  function mailEnv() {
    const sent: { to: string; subject: string }[] = [];
    const api = { ...E, EMAIL: { async send(m: any) { sent.push(m); return { messageId: "m" }; } } };
    return { env: webEnv({ INTERNAL: internalApi(api) }), sent, code: () => sent.at(-1)!.subject.slice(0, 6) };
  }

  it("asks for the address, then the code, and signs in with a session cookie", async () => {
    const m = mailEnv();
    const form = await get("/auth/email?next=%2F%3Fsettings%3Dsync", undefined, m.env);
    expect(form.status).toBe(200);
    const fh = await form.text();
    expect(fh).toContain('type="email"');
    expect(fh).not.toContain("<script");
    const sent = await post("/auth/email", { email: "Web.Mail@Example.com", next: "/?settings=sync" }, undefined, SITE, m.env);
    expect(sent.status).toBe(200);
    const ch = await sent.text();
    expect(ch).toContain("web.mail@example.com");
    expect(ch).toContain('autocomplete="one-time-code"');
    expect(m.sent).toHaveLength(1);
    const wrong = await post("/auth/email/verify", { email: "web.mail@example.com", code: m.code() === "000000" ? "111111" : "000000", next: "/?settings=sync" }, undefined, SITE, m.env);
    expect(await wrong.text()).toContain("That code isn&#39;t right");
    const ok = await post("/auth/email/verify", { email: "web.mail@example.com", code: m.code(), next: "/?settings=sync" }, undefined, SITE, m.env);
    expect(ok.status).toBe(303);
    expect(ok.headers.get("Location")).toBe("/?settings=sync");
    expect(ok.headers.get("Set-Cookie")).toMatch(/^__Host-quiet_session=qs_/);
    // Another site can't post these forms.
    expect((await post("/auth/email", { email: "x@example.com" }, undefined, "https://evil.test", m.env)).status).toBe(403);
    // The start page offers it.
    expect(await (await get("/?next=%2F", undefined, m.env)).text()).toContain("/auth/email?next=");
  });

  it("says when the address isn't one, and keeps the code page when asked again within the minute", async () => {
    const m = mailEnv();
    expect(await (await post("/auth/email", { email: "nope" }, undefined, SITE, m.env)).text()).toContain("look like an email address");
    await post("/auth/email", { email: "twice@example.com" }, undefined, SITE, m.env);
    const again = await post("/auth/email", { email: "twice@example.com" }, undefined, SITE, m.env);
    expect(await again.text()).toContain("A code was sent a moment ago");
    expect(m.sent).toHaveLength(1);
  });

  it("adds an email to the account signed in here", async () => {
    const m = mailEnv();
    const cookie = await webSignIn("web-linker@example.com");
    await post("/auth/email", { email: "second@example.com", link: "1" }, cookie, SITE, m.env);
    const r = await post("/auth/email/verify", { email: "second@example.com", code: m.code(), link: "1" }, cookie, SITE, m.env);
    expect(r.headers.get("Location")).toBe("/?settings=sync&linked=email");
    const me = (await (await call2("/v1/me", cookie)).json()) as any;
    expect(me.sign_ins.map((s: any) => s.provider)).toEqual(["google", "email"]);
  });

  it("asks an email-only account to sign in again with email before deleting it", async () => {
    const m = mailEnv();
    await post("/auth/email", { email: "only-mail@example.com" }, undefined, SITE, m.env);
    const r = await post("/auth/email/verify", { email: "only-mail@example.com", code: m.code() }, undefined, SITE, m.env);
    const cookie = r.headers.get("Set-Cookie")!.split(";")[0];
    await E.DB.prepare("UPDATE sessions SET created_at = created_at - 3600000 WHERE user_id = (SELECT user_id FROM identities WHERE subject = 'only-mail@example.com')").run();
    const d = await post("/settings/account/delete", { confirm: "only-mail@example.com" }, cookie, SITE, m.env);
    expect(d.headers.get("Location")).toBe("/auth/email?next=%2F%3Fsettings%3Dsync&email=only-mail%40example.com");
  });
});

describe("signing in from a browser inside another app", () => {
  const WECHAT = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 MicroMessenger/8.0.50(0x18003237) NetType/WIFI Language/zh_CN";
  const SAFARI = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
  const FEISHU_ANDROID = "Mozilla/5.0 (Linux; Android 14; Pixel 8 Build/AP1A; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/126.0 Mobile Safari/537.36 Lark/7.20.0";
  const open = (ua: string, lang = "zh-CN,zh;q=0.9") => web.fetch(new Request(`${SITE}/auth/google?next=%2F`, { headers: { "User-Agent": ua, "Accept-Language": lang }, redirect: "manual" }), webEnv({ GOOGLE_WEB_CLIENT_ID: "id", GOOGLE_WEB_CLIENT_SECRET: "secret" } as Partial<WebEnv>));

  it("says to open the page in a browser, with the link to copy and the emailed code, instead of Google's refusal", async () => {
    for (const ua of [WECHAT, FEISHU_ANDROID]) {
      const r = await open(ua);
      expect(r.status).toBe(200);
      const body = await r.text();
      expect(body).toContain("请在 Safari 或 Chrome 中打开");
      expect(body).toContain(`value="${SITE}/"`);
      expect(body).toContain('href="/auth/email?next=%2F"');
      const nonce = /<script nonce="([^"]+)">/.exec(body)?.[1];
      expect(r.headers.get("Content-Security-Policy")).toContain(`script-src 'nonce-${nonce}'`);
    }
    expect(await (await open(WECHAT, "en-US")).text()).toContain("Open this page in Safari or Chrome");
  });

  it("goes straight to Google from the phone's own browser", async () => {
    const r = await open(SAFARI);
    expect(r.status).toBe(302);
    expect(r.headers.get("Location")).toMatch(/^https:\/\/accounts\.google\.com\//);
  });
});
