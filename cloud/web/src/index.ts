// Worker "web" (app.quiet.md), lane L2 of docs/design/cloud-sync.md §14:
// signing in on the web (§4.3), the web client at / (§12), whose Settings ›
// Sync is the account (§0.2: the old /account… and /settings/account open it,
// and its 注销 posts to /settings/account/delete), privacy, terms, status, and the
// page the desktop shows when its sign-in is done.
//
// Signing in: Google's authorization code flow with PKCE (S256), state and
// nonce kept in a short-lived __Host- cookie; the code is exchanged here
// with the web client's secret, and the id_token goes to the api Worker
// (Internal.signIn), which checks it like the app's and opens a 'web'
// session. The session token lives in an HttpOnly, Secure, SameSite=Lax
// __Host- cookie; sessions are read from the shared D1. Every change is a
// POST whose Origin must be this site. Everything about an account goes
// through Internal with the session's user id, never an id from the request.

import type { InternalApi } from "../../api/src/ops";
import { EMAIL_CODE_EXPIRED, EMAIL_CODE_WRONG, LINK_HAS_ONE, LINK_IN_USE, type DeletedLibrary, type Export, type Library, type LinkSignIn, type Me, type Session as Signin } from "../../shared/api";
import { APP_SECURITY, APPLE, EMAIL, GOOGLE, ICON, ago, bytes, date, h, page, time, SECURITY } from "./html";
import { PRIVACY, TERMS } from "./legal";

type Remote<T> = { [K in keyof T]: T[K] extends (...a: infer A) => infer R ? (...a: A) => R : never };

export interface Env {
  ENVIRONMENT: string;
  /** The api Worker's public origin. */
  API: string;
  DB: D1Database;
  INTERNAL: Remote<InternalApi>;
  /** The api Worker itself: the web client's `/v1/*` requests go there unchanged, cookie and all. */
  API_WORKER: Fetcher;
  /** The web client's files (public/, built by web/build-cloud.sh). */
  ASSETS: Fetcher;
  GOOGLE_WEB_CLIENT_ID?: string;
  GOOGLE_WEB_CLIENT_SECRET?: string;
  /** Sign in with Apple's Services ID for the web (`com.s1dashu.quietmd.web`, public), whose return URLs are this site's /auth/apple/callback. */
  APPLE_SERVICES_ID?: string;
}

const SESSION = "__Host-quiet_session";
const OAUTH = "__Host-quiet_oauth";
/** Sign in with Apple under way (state, nonce, what for), and Apple's answer on its way to /auth/apple/finish. */
const APPLE_STATE = "__Host-quiet_apple", APPLE_ANSWER = "__Host-quiet_apple_answer";
const DAY = 86_400_000;
const WEB_LIFETIME = 30 * DAY;
/** The client opened to Settings › Sync, where the account is. */
const SYNC = "/?settings=sync";
/** Deleting the account wants a sign-in this recent (§10). */
const RECENT = 10 * 60_000;
/**
 * Signing out (from the client or from a page) and deleting the account leave nothing of the
 * account in this browser (a shared computer): the client's copies (OPFS), the sidebar's and the window's pictures
 * and the account row (localStorage), the service worker's and the HTTP cache's files.
 */
const CLEAR_SITE = '"cache", "storage"';
/**
 * The client's sign-out says it has cleared this browser itself (its copies, localStorage), with this
 * header: no Clear-Site-Data then, over which Chrome took 13–16 s before the page could go on.
 */
const CLEARED = "Quiet-Cleared";

interface Session { user: string; email: string; name: string; picture: string | null; created: number; hash: string }

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    try { return await route(req, env); }
    catch (e) {
      console.error(e);
      return page({ title: "Something went wrong", narrow: true, status: 500 }, `<h1>Something went wrong</h1><p class="lede">Please try again in a moment.</p>`);
    }
  },
} satisfies ExportedHandler<Env>;

async function route(req: Request, env: Env): Promise<Response> {
  const url = new URL(req.url);
  const p = url.pathname, m = req.method;
  // The web client's calls: the api Worker checks the session (this site's cookie) and the Origin itself.
  if (p.startsWith("/v1/")) return env.API_WORKER.fetch(req);
  // The client's files kept compressed (the edge serves the rest, in /a/, itself).
  if (p.startsWith("/z/")) return (await compressed(req, url, env)) ?? new Response("Not found", { status: 404, headers: SECURITY });
  // Addresses of before the web client was the site: the client's first home, the account page's.
  if (p === "/app" || p === "/app/" || p === "/app/index.html") return redirect(`/${url.search}`);
  // The account is Settings › Sync in the client: the account page's addresses (and older ones) open there.
  if (m === "GET" && (p === "/account" || p.startsWith("/account/") || p === "/settings/account" || p === "/settings/account/")) return redirect(SYNC);
  // Apple answers with a POST from its own site (form_post), which carries none of this site's
  // cookies: it is only kept, in a cookie, for /auth/apple/finish, which checks it against the state.
  if (p === "/auth/apple/callback" && m === "POST") return appleCallback(req);
  if (m === "POST" && !sameOrigin(req, url)) return page({ title: "Not allowed", narrow: true, status: 403 }, `<h1>Not allowed</h1><p class="lede">That request didn't come from this site.</p>`);
  if (m !== "GET" && m !== "HEAD" && m !== "POST") return new Response("Method not allowed", { status: 405, headers: SECURITY });

  if (p === "/privacy") return legal(req, env, "Privacy policy", PRIVACY);
  if (p === "/terms") return legal(req, env, "Terms of service", TERMS);
  if (p === "/status") return statusPage(req, env);
  if (p === "/signed-in" || p === "/auth/desktop-done") return desktopDone(url);
  if (p === "/sign-in" || p === "/login") return redirect(`/${url.search}`);
  if (p === "/robots.txt") return new Response("User-agent: *\nDisallow: /settings/\nDisallow: /auth/\n", { headers: { "Content-Type": "text/plain" } });

  if (p === "/auth/google" && m === "GET") return inApp(req) ? inAppPage(req, url) : googleStart(url, env);
  if (p === "/auth/google/callback" && m === "GET") return googleCallback(req, url, env);
  if (p === "/auth/apple" && m === "GET") return appleStart(url, env);
  if (p === "/auth/apple/finish" && m === "GET") return appleFinish(req, env);
  if (p === "/auth/email" && m === "GET") return emailForm(url);
  if (p === "/auth/email" && m === "POST") return emailSend(req, env);
  if (p === "/auth/email/verify" && m === "POST") return emailVerify(req, env);
  if (p === "/auth/test" && m === "POST" && (env.ENVIRONMENT === "staging" || env.ENVIRONMENT === "dev")) return testSignIn(req, env);
  if (p === "/auth/sign-out" && m === "POST") return signOut(req, env);
  if (p === "/settings/account/deleted") return page({ title: "Account deleted", narrow: true }, `<div class="center"><div class="big-icon">${ICON}<circle cx="12" cy="12" r="9"/><path d="m8 12.5 2.6 2.5L16 9.5"/></svg></div><h1>Your account is being deleted</h1><p class="lede">You're signed out everywhere. Your folders, their history and your account details will be gone within 24 hours. The files on your computers stay where they are.</p></div>`);

  // The site is the web client (§12), signed in or not (signed out it opens on this browser's
  // folders and offers to sign in): sent without looking up the session first, which it doesn't
  // need. The start page is for a sign-in that went wrong or that another page asked for
  // (`next`), and for a site without the client built.
  if (p === "/" && !url.searchParams.has("error") && !url.searchParams.has("next")) { const c = await client(req, url, env, async () => !!(await session(req, env))); if (c) return c; }
  const s = await session(req, env);
  if (p === "/") return home(url, env);
  if (!p.startsWith("/settings/account")) return page({ title: "Not found", narrow: true, status: 404, signedIn: !!s }, `<h1>Not found</h1><p class="lede">There's no page here. <a href="/">Go to the start.</a></p>`);
  if (!s) return m === "GET" ? redirect(`/?next=${encodeURIComponent(p)}`) : redirect("/");

  // Deleting the account (from the client's Settings › Sync, which posts here): with a sign-in this
  // recent, else Google again first and back to Settings › Sync to confirm once more.
  if (m === "POST" && p === "/settings/account/delete") {
    if (Date.now() - s.created > RECENT) return redirect(await reauth(env, s));
    const form = await req.formData();
    const res = await env.INTERNAL.deleteAccount(s.user, String(form.get("confirm") ?? ""));
    if (!res.ok) return redirect(SYNC);
    return redirect("/settings/account/deleted", { "Set-Cookie": clear(SESSION), "Clear-Site-Data": CLEAR_SITE });
  }
  return page({ title: "Not found", narrow: true, status: 404, signedIn: true }, `<h1>Not found</h1>`);
}

// ---- Cookies, sessions, origin ----

function cookie(req: Request, name: string): string | null {
  for (const part of (req.headers.get("Cookie") ?? "").split(";")) {
    const i = part.indexOf("=");
    if (i > 0 && part.slice(0, i).trim() === name) return part.slice(i + 1).trim();
  }
  return null;
}
const setCookie = (name: string, value: string, maxAge: number) => `${name}=${value}; Path=/; Max-Age=${Math.floor(maxAge / 1000)}; HttpOnly; Secure; SameSite=Lax`;
const clear = (name: string) => `${name}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Lax`;

/** A change must come from a page of this site: its Origin, or failing that the browser's Sec-Fetch-Site. */
function sameOrigin(req: Request, url: URL): boolean {
  const o = req.headers.get("Origin");
  if (o) return o === url.origin;
  return req.headers.get("Sec-Fetch-Site") === "same-origin";
}

function redirect(to: string, headers: Record<string, string> = {}): Response {
  return new Response(null, { status: 303, headers: { Location: to, "Cache-Control": "no-store", ...headers } });
}

async function sha256hex(s: string): Promise<string> {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function b64url(b: Uint8Array): string { return btoa(String.fromCharCode(...b)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""); }
const random = (n = 32) => b64url(crypto.getRandomValues(new Uint8Array(n)));

async function session(req: Request, env: Env): Promise<Session | null> {
  const token = cookie(req, SESSION);
  if (!token || !/^qs_[a-z2-7]{20,80}$/.test(token)) return null;
  const hash = await sha256hex(token);
  const r = await env.DB.prepare("SELECT s.user_id, s.created_at, s.last_seen, s.expires_at, s.revoked_at, u.email, u.name, u.picture, u.deleted_at FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ? AND s.kind = 'web'").bind(hash).first<any>();
  const t = Date.now();
  if (!r || r.revoked_at || r.deleted_at || r.expires_at < t) return null;
  if (t - r.last_seen > 3_600_000) await env.DB.prepare("UPDATE sessions SET last_seen = ?, expires_at = ? WHERE token_hash = ?").bind(t, t + WEB_LIFETIME, hash).run();
  return { user: r.user_id, email: r.email, name: r.name, picture: r.picture, created: r.created_at, hash };
}

/** Where to go after signing in: a path on this site only. */
const safeNext = (n: string | null) => (n && /^\/[a-z0-9/_#?=-]*$/i.test(n) && !n.startsWith("//") ? n : "/");

function deviceName(req: Request): string {
  const ua = req.headers.get("User-Agent") ?? "";
  const browser = /Edg\//.test(ua) ? "Edge" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "a browser";
  const os = /iPhone|iPad/.test(ua) ? "iOS" : /Android/.test(ua) ? "Android" : /Mac OS X/.test(ua) ? "macOS" : /Windows/.test(ua) ? "Windows" : /Linux/.test(ua) ? "Linux" : "";
  return os ? `${browser} on ${os}` : browser;
}

// ---- Signing in ----

const configured = (env: Env) => !!(env.GOOGLE_WEB_CLIENT_ID && env.GOOGLE_WEB_CLIENT_SECRET);

/**
 * A browser inside another app (WeChat, QQ, Feishu, DingTalk, Weibo, Douyin, Facebook, Instagram,
 * LINE, an Android WebView, or an iOS one, which doesn't call itself Safari): Google won't sign in
 * there (403 disallowed_useragent), and some never reach accounts.google.com at all.
 */
export function inApp(req: Request): boolean {
  const ua = req.headers.get("User-Agent") ?? "";
  if (/MicroMessenger|\bQQ\/|Lark\/|Feishu|DingTalk|AliApp|Weibo|aweme|BytedanceWebview|NewsArticle|xhsdiscover|FBAN|FBAV|Instagram|\bLine\/|; wv\)/i.test(ua)) return true;
  return /iPhone|iPad|iPod/.test(ua) && !/Safari\//.test(ua);
}

/** In such a browser, instead of Google's refusal: open the page in the phone's browser (the link to copy), or sign in with an emailed code. */
function inAppPage(req: Request, url: URL): Response {
  const zh = /^zh/i.test(req.headers.get("Accept-Language") ?? "");
  const t = (c: string, e: string) => zh ? c : e;
  const next = safeNext(url.searchParams.get("next"));
  const link = `${url.origin}${next}`, nonce = random();
  return page({ title: t("请在浏览器中打开 · Quiet", "Open in your browser · Quiet"), narrow: true, noindex: true }, `
    <h1>${t("请在 Safari 或 Chrome 中打开", "Open this page in Safari or Chrome")}</h1>
    <p class="lede">${t("Google 不允许在 App 内置的浏览器里登录。点右上角的「…」，选「在浏览器中打开」；或者复制链接，粘贴到 Safari 或 Chrome。", "Google doesn't allow signing in inside an app's built-in browser. Tap ··· at the top right and choose Open in Browser, or copy the link into Safari or Chrome.")}</p>
    <div class="card">
      <p><input id="link" type="text" value="${h(link)}" readonly aria-label="${t("链接", "Link")}" onclick="this.select()"></p>
      <p><button class="btn primary big" type="button" id="copy">${t("复制链接", "Copy link")}</button></p>
    </div>
    <p class="muted center">${t("也可以不用 Google：", "Or without Google: ")}<a href="/auth/email?${new URLSearchParams({ next })}">${t("用邮箱验证码登录", "sign in with an emailed code")}</a></p>
    <script nonce="${nonce}">document.getElementById("copy").onclick=async function(){var i=document.getElementById("link");try{await navigator.clipboard.writeText(i.value)}catch(e){i.select();document.execCommand("copy")}this.textContent=${JSON.stringify(t("已复制", "Copied"))}}</script>`,
    // Pages run no script; this one runs its copy button's (the nonce, made for this answer).
    { "Cache-Control": "no-store", "Content-Security-Policy": `${SECURITY["Content-Security-Policy"]}; script-src 'nonce-${nonce}'` });
}

async function googleStart(url: URL, env: Env): Promise<Response> {
  if (!configured(env)) return redirect("/?error=not_configured");
  const state = random(), verifier = random(48), nonce = random();
  const challenge = b64url(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))));
  const next = safeNext(url.searchParams.get("next"));
  const q = new URLSearchParams({
    client_id: env.GOOGLE_WEB_CLIENT_ID!, redirect_uri: `${url.origin}/auth/google/callback`, response_type: "code",
    scope: "openid email profile", state, nonce, code_challenge: challenge, code_challenge_method: "S256", prompt: "select_account",
  });
  const value = [state, verifier, nonce, enc64(next), url.searchParams.get("link") === "1" ? "link" : ""].join(".");
  return new Response(null, { status: 302, headers: { Location: `https://accounts.google.com/o/oauth2/v2/auth?${q}`, "Set-Cookie": setCookie(OAUTH, value, 600_000), "Cache-Control": "no-store" } });
}

async function googleCallback(req: Request, url: URL, env: Env): Promise<Response> {
  const fail = (code: string) => redirect(`/?error=${code}`, { "Set-Cookie": clear(OAUTH) });
  if (!configured(env)) return fail("not_configured");
  if (url.searchParams.get("error")) return fail(url.searchParams.get("error") === "access_denied" ? "cancelled" : "google");
  const [state, verifier, nonce, next64, mode] = (cookie(req, OAUTH) ?? "").split(".");
  const code = url.searchParams.get("code");
  if (!state || !verifier || !nonce || !code || url.searchParams.get("state") !== state) return fail("state");
  const r = await fetch("https://oauth2.googleapis.com/token", {
    method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams({ code, client_id: env.GOOGLE_WEB_CLIENT_ID!, client_secret: env.GOOGLE_WEB_CLIENT_SECRET!, redirect_uri: `${url.origin}/auth/google/callback`, grant_type: "authorization_code", code_verifier: verifier }),
  });
  const tok = await r.json().catch(() => ({})) as { id_token?: string };
  if (!r.ok || !tok.id_token) return fail("google");
  if (mode === "link") return linked(req, env, OAUTH, "google", { provider: "google", id_token: tok.id_token }, nonce);
  const signed = await env.INTERNAL.signIn(tok.id_token, nonce, deviceName(req), req.headers.get("CF-Connecting-IP"));
  if (!signed.ok) return fail(signInError(signed.code));
  await endPrevious(req, env);
  return new Response(null, { status: 303, headers: [["Location", safeNext(dec64(next64 ?? ""))], ["Set-Cookie", setCookie(SESSION, signed.value.token, WEB_LIFETIME)], ["Set-Cookie", clear(OAUTH)], ["Cache-Control", "no-store"]] });
}

/** The start page's message for a sign-in the api Worker refused. */
function signInError(code: string, by = "google"): string {
  return code === "forbidden" ? "deleted" : code === "rate_limited" || code === "closed_beta" ? code : by;
}

const enc64 = (s: string) => b64url(new TextEncoder().encode(s));
const dec64 = (s: string) => { try { return new TextDecoder().decode(Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0))); } catch { return ""; } };

/**
 * Adding a way to sign in to the account signed in here (Settings › Sync › Ways to sign in), then
 * back there: `linked=<provider>`, or `link_error=` `in_use` (it signs in to another account with
 * folders), `has_one` (this account has another of that provider), `signed_out` or `failed`.
 */
async function linked(req: Request, env: Env, flow: string, provider: string, b: LinkSignIn, nonce: string | null): Promise<Response> {
  const back = (q: string) => new Response(null, { status: 303, headers: [["Location", `${SYNC}&${q}`], ["Set-Cookie", clear(flow)], ...(flow === APPLE_STATE ? [["Set-Cookie", clear(APPLE_ANSWER)]] : []), ["Cache-Control", "no-store"]] as [string, string][] });
  const s = await session(req, env);
  if (!s) return back("link_error=signed_out");
  const r = await env.INTERNAL.link(s.user, b, nonce);
  if (r.ok) return back(`linked=${provider}`);
  return back(`link_error=${r.message === LINK_IN_USE ? "in_use" : r.message === LINK_HAS_ONE ? "has_one" : "failed"}`);
}

// Sign in with Apple (cloud-sync.md §4.4): Apple's page with the web's Services ID, answering by
// form_post. Three uses: signing in here, adding Apple to the account signed in here (`link=1`), and
// the desktop's sign-in (`desktop=<port>&state=…&nonce_hash=…`: the answer goes on to the app's
// 127.0.0.1 port, which hands it to the service itself; the clear nonce never leaves the app).

const appleReady = (env: Env) => !!env.APPLE_SERVICES_ID;

async function appleStart(url: URL, env: Env): Promise<Response> {
  const q = url.searchParams, port = q.get("desktop");
  const desktop = port !== null;
  if (desktop && !(/^\d{2,5}$/.test(port) && /^[\w-]{16,128}$/.test(q.get("state") ?? "") && /^[0-9a-f]{64}$/.test(q.get("nonce_hash") ?? ""))) return desktopDone(new URL(`${url.origin}/auth/desktop-done?error=bad_request`));
  if (!appleReady(env)) return redirect(desktop ? "/auth/desktop-done?error=not_configured" : "/?error=not_configured");
  const mode = desktop ? "desktop" : q.get("link") === "1" ? "link" : "signin";
  const state = random(), nonce = desktop ? "" : random();
  const value = [state, nonce, mode, enc64(safeNext(q.get("next"))), desktop ? port : "", desktop ? q.get("state")! : ""].join(".");
  const a = new URLSearchParams({
    client_id: env.APPLE_SERVICES_ID!, redirect_uri: `${url.origin}/auth/apple/callback`, response_type: "code id_token", response_mode: "form_post",
    scope: "name email", state, nonce: desktop ? q.get("nonce_hash")! : await sha256hex(nonce),
  });
  return new Response(null, { status: 302, headers: { Location: `https://appleid.apple.com/auth/authorize?${a}`, "Set-Cookie": setCookie(APPLE_STATE, value, 600_000), "Cache-Control": "no-store" } });
}

/** Apple's answer (state, code, id_token, the name the first time, or error): kept for /auth/apple/finish, a top-level GET that carries this site's cookies. */
async function appleCallback(req: Request): Promise<Response> {
  const f = await req.formData().catch(() => null);
  const get = (k: string) => String(f?.get(k) ?? "").slice(0, 4096);
  let name = "";
  try { const u = JSON.parse(get("user") || "{}"); name = [u?.name?.firstName, u?.name?.lastName].filter((x) => typeof x === "string" && x).join(" ").slice(0, 100); } catch { /* none */ }
  const answer = enc64(JSON.stringify({ s: get("state"), t: get("id_token"), c: get("code"), n: name, e: get("error") }));
  return redirect("/auth/apple/finish", answer.length < 3900 ? { "Set-Cookie": setCookie(APPLE_ANSWER, answer, 300_000) } : {});
}

async function appleFinish(req: Request, env: Env): Promise<Response> {
  const [state, nonce, mode, next64, port, dstate] = (cookie(req, APPLE_STATE) ?? "").split(".");
  let a: { s?: string; t?: string; c?: string; n?: string; e?: string } = {};
  try { a = JSON.parse(dec64(cookie(req, APPLE_ANSWER) ?? "")) ?? {}; } catch { /* none */ }
  const go = (to: string, more: [string, string][] = []) => new Response(null, { status: 303, headers: [["Location", to], ["Set-Cookie", clear(APPLE_STATE)], ["Set-Cookie", clear(APPLE_ANSWER)], ["Cache-Control", "no-store"], ...more] });
  const toApp = (q: Record<string, string>) => go(`http://127.0.0.1:${port}/apple?${new URLSearchParams({ state: dstate, ...q })}`);
  const fail = (code: string) => mode === "desktop" && /^\d{2,5}$/.test(port ?? "") ? toApp({ error: code }) : mode === "link" ? go(`${SYNC}&link_error=${code === "cancelled" ? "cancelled" : "failed"}`) : go(`/?error=${code}`);
  if (!state || a.s !== state) return fail("state");
  if (a.e) return fail(a.e === "user_cancelled_authorize" ? "cancelled" : "apple");
  if (!a.t) return fail("apple");
  if (mode === "desktop") return toApp({ id_token: a.t, code: a.c ?? "", name: a.n ?? "" });
  if (mode === "link") return linked(req, env, APPLE_STATE, "apple", { provider: "apple", identity_token: a.t, authorization_code: a.c || undefined, nonce, name: a.n || undefined }, null);
  const signed = await env.INTERNAL.signInApple(a.t, a.c || null, nonce, a.n ?? "", deviceName(req), req.headers.get("CF-Connecting-IP"));
  if (!signed.ok) return fail(signInError(signed.code, "apple"));
  await endPrevious(req, env);
  return go(safeNext(dec64(next64 ?? "")), [["Set-Cookie", setCookie(SESSION, signed.value.token, WEB_LIFETIME)]]);
}

/** Signing in again before deleting the account: with one of the account's own ways, Google first, back to Settings › Sync. */
async function reauth(env: Env, s: Session): Promise<string> {
  const rows = (await env.DB.prepare("SELECT provider, email FROM identities WHERE user_id = ?").bind(s.user).all<{ provider: string; email: string }>()).results;
  const next = encodeURIComponent(SYNC);
  if (rows.some((r) => r.provider === "google")) return `/auth/google?next=${next}`;
  if (rows.some((r) => r.provider === "apple") && appleReady(env)) return `/auth/apple?next=${next}`;
  const e = rows.find((r) => r.provider === "email")?.email;
  return e ? `/auth/email?next=${next}&email=${encodeURIComponent(e)}` : `/?next=${next}&msg=reauth`;
}

// Signing in with a code sent by email (cloud-sync.md §4.6): the address, then the code, each a form
// posted here and handed to the api Worker (Internal), which sends the code and checks it. Two uses:
// signing in here, and adding the address to the account signed in here (`link=1`). Nothing is kept
// in the browser between the two pages but the address in the second form.

const EMAIL_ERRORS: Record<string, string> = {
  bad_request: "That doesn't look like an email address.",
  rate_limited: "Too many codes asked for just now. Please wait a little and try again.",
  unavailable: "The email couldn't be sent just now. Please try again in a moment.",
  wrong: "That code isn't right. Check the email and try again.",
  expired: "That code has expired or was already used. Send a new one.",
  failed: "Something went wrong. Please try again.",
};

const hidden = (next: string, link: boolean) => `<input type="hidden" name="next" value="${h(next)}">${link ? `<input type="hidden" name="link" value="1">` : ""}`;

function emailForm(url: URL, error = "", email = url.searchParams.get("email") ?? "", next = safeNext(url.searchParams.get("next")), link = url.searchParams.get("link") === "1"): Response {
  return page({ title: "Sign in with email · Quiet", narrow: true, noindex: true, status: error ? 400 : 200 }, `
    <h1>${link ? "Add an email" : "Sign in with email"}</h1>
    <p class="lede">${link ? "We'll send a code to the address. Once it's added, you can sign in to this account with it too." : "We'll send a 6-digit code to your email. No password needed."}</p>
    ${error ? `<p class="note err">${h(error)}</p>` : ""}
    <form class="card" method="post" action="/auth/email">${hidden(next, link)}
      <p><input type="email" name="email" value="${h(email)}" placeholder="you@example.com" autocomplete="email" autocapitalize="off" spellcheck="false" required autofocus aria-label="Email"></p>
      <p><button class="btn primary big">Send code</button></p>
      ${link ? "" : `<p class="muted center">By signing in you agree to the <a href="/terms">terms</a> and the <a href="/privacy">privacy policy</a>.</p>`}
    </form>
    <p class="muted center"><a href="${link ? SYNC : `/?next=${encodeURIComponent(next)}`}">${link ? "Back to Settings" : "Other ways to sign in"}</a></p>`);
}

function codeForm(email: string, next: string, link: boolean, note = "", err = true): Response {
  return page({ title: "Enter the code · Quiet", narrow: true, noindex: true }, `
    <h1>Check your email</h1>
    <p class="lede">We sent a 6-digit code to <b>${h(email)}</b>. It works for 10 minutes.</p>
    ${note ? `<p class="note ${err ? "err" : "ok"}">${h(note)}</p>` : ""}
    <form class="card" method="post" action="/auth/email/verify">${hidden(next, link)}<input type="hidden" name="email" value="${h(email)}">
      <p><input type="text" name="code" inputmode="numeric" autocomplete="one-time-code" maxlength="20" placeholder="123456" required autofocus aria-label="Code" style="font-size:20px;letter-spacing:4px;text-align:center;height:44px"></p>
      <p><button class="btn primary big">${link ? "Add" : "Sign in"}</button></p>
    </form>
    <form method="post" action="/auth/email" class="center">${hidden(next, link)}<input type="hidden" name="email" value="${h(email)}">
      <p class="muted">Didn't get it? Look in spam, or <button class="btn" style="height:28px;padding:0 8px;font-size:13px">send a new code</button></p></form>
    <p class="muted center"><a href="/auth/email?${new URLSearchParams({ next, ...(link ? { link: "1" } : {}) })}">Use another email</a></p>`);
}

async function emailSend(req: Request, env: Env): Promise<Response> {
  const f = await req.formData();
  const email = String(f.get("email") ?? "").slice(0, 300), next = safeNext(String(f.get("next") ?? "")), link = f.get("link") === "1";
  const r = await env.INTERNAL.emailStart(email, req.headers.get("CF-Connecting-IP"));
  const address = email.trim().toLowerCase();
  if (r.ok) return codeForm(address, next, link, "");
  // Asked again within the minute: the code already sent still works.
  if (r.code === "rate_limited" && (r.retry_after ?? 600) <= 60) return codeForm(address, next, link, `A code was sent a moment ago. You can ask for another in ${r.retry_after ?? 60} seconds.`, false);
  return emailForm(new URL(req.url), EMAIL_ERRORS[r.code] ?? EMAIL_ERRORS.failed, email, next, link);
}

async function emailVerify(req: Request, env: Env): Promise<Response> {
  const f = await req.formData();
  const email = String(f.get("email") ?? "").slice(0, 300), code = String(f.get("code") ?? "").slice(0, 40), next = safeNext(String(f.get("next") ?? "")), link = f.get("link") === "1";
  const again = (m: string) => m === EMAIL_CODE_WRONG ? codeForm(email, next, link, EMAIL_ERRORS.wrong) : m === EMAIL_CODE_EXPIRED ? codeForm(email, next, link, EMAIL_ERRORS.expired) : null;
  if (link) {
    const s = await session(req, env);
    if (!s) return redirect(`${SYNC}&link_error=signed_out`);
    const r = await env.INTERNAL.link(s.user, { provider: "email", email, code }, null);
    if (r.ok) return redirect(`${SYNC}&linked=email`);
    return again(r.message) ?? redirect(`${SYNC}&link_error=${r.message === LINK_IN_USE ? "in_use" : r.message === LINK_HAS_ONE ? "has_one" : "failed"}`);
  }
  const signed = await env.INTERNAL.signInEmail(email, code, deviceName(req), req.headers.get("CF-Connecting-IP"));
  if (!signed.ok) return (signed.code === "unauthorized" ? again(signed.message) : null) ?? (signed.code === "rate_limited" ? codeForm(email, next, link, EMAIL_ERRORS.rate_limited) : redirect(`/?error=${signInError(signed.code, "email")}`));
  await endPrevious(req, env);
  return redirect(next, { "Set-Cookie": setCookie(SESSION, signed.value.token, WEB_LIFETIME) });
}

/** Staging only: the api Worker's `test:<secret>:<email>` sign-in, for automated checks of these pages. */
async function testSignIn(req: Request, env: Env): Promise<Response> {
  const form = await req.formData();
  const signed = await env.INTERNAL.signIn(String(form.get("id_token") ?? ""), null, deviceName(req), req.headers.get("CF-Connecting-IP"));
  if (!signed.ok) return redirect(`/?error=${signInError(signed.code)}`);
  await endPrevious(req, env);
  return redirect(safeNext(String(form.get("next") ?? "")), { "Set-Cookie": setCookie(SESSION, signed.value.token, WEB_LIFETIME) });
}

/** This browser's session cookie, if any, ends: signing out, or signing in again over it. */
async function endPrevious(req: Request, env: Env) {
  const token = cookie(req, SESSION);
  if (token) await env.DB.prepare("UPDATE sessions SET revoked_at = ? WHERE token_hash = ? AND kind = 'web' AND revoked_at IS NULL").bind(Date.now(), await sha256hex(token)).run();
}

async function signOut(req: Request, env: Env): Promise<Response> {
  await endPrevious(req, env);
  return redirect("/?msg=signed_out", { "Set-Cookie": clear(SESSION), ...(req.headers.get(CLEARED) === "1" ? {} : { "Clear-Site-Data": CLEAR_SITE }) });
}

// ---- The web client ----

/**
 * The web client (§12) is the site: `/` is its page, signed in or not (never kept:
 * it is the one file whose name stays; web/sw.js keeps its own copy and knows it by
 * X-Quiet-Shell). Its other files are under names by their content: in /a/, which the edge
 * serves itself (wrangler.jsonc, public/_headers), and in /z/, compressed(). Null: not built.
 */
async function client(req: Request, url: URL, env: Env, signedIn: () => Promise<boolean>): Promise<Response | null> {
  if (req.method !== "GET" && req.method !== "HEAD") return null;
  const r = await env.ASSETS.fetch(new Request(new URL("/index.html", url.origin), { method: req.method }));
  if (!r.ok) return (await signedIn()) ? page({ title: "Not available", narrow: true, status: 503, signedIn: true }, `<h1>Quiet on the web isn't here yet</h1><p class="lede">Please use the Quiet app for now. You can manage your account in the app, under Settings › Sync.</p>`) : null;
  const out = new Response(r.body, { status: 200, headers: { ...APP_SECURITY, "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", "X-Quiet-Shell": "1" } });
  return out;
}

const TYPES: Record<string, string> = { wasm: "application/wasm", bin: "application/octet-stream", js: "text/javascript; charset=utf-8", ttf: "font/ttf" };

/**
 * A client file kept as brotli at its highest level (`<name>.br`: the wasm and the late
 * assets, smaller than the edge's own compression), sent as it is. Every browser that
 * runs the client (it needs OPFS) takes brotli.
 */
async function compressed(req: Request, url: URL, env: Env): Promise<Response | null> {
  if (req.method !== "GET" && req.method !== "HEAD") return null;
  const type = TYPES[url.pathname.split(".").pop() ?? ""];
  if (!type) return null;
  const r = await env.ASSETS.fetch(new Request(new URL(`${url.pathname}.br`, url.origin), req));
  if (r.status !== 200 && r.status !== 304) return null;
  const headers: Record<string, string> = { ...SECURITY, "Content-Type": type, "Cache-Control": "public, max-age=31536000, immutable", Vary: "Accept-Encoding" };
  const etag = r.headers.get("ETag");
  if (etag) headers.ETag = etag;
  if (r.status === 304) return new Response(null, { status: 304, headers });
  return new Response(r.body, { status: 200, headers: { ...headers, "Content-Encoding": "br" }, encodeBody: "manual" });
}

// ---- Pages ----

const ERRORS: Record<string, string> = {
  not_configured: "Signing in on the web isn't available yet. You can sign in from the Quiet app, in Settings › Sync.",
  cancelled: "Signing in was cancelled.",
  state: "That sign-in link expired or was opened in another browser. Please try again.",
  google: "Google couldn't confirm the sign-in. Please try again.",
  apple: "Apple couldn't confirm the sign-in. Please try again.",
  email: "Signing in with email didn't work. Please try again.",
  deleted: "This account is being deleted. You can sign up again once that's done, within 24 hours.",
  rate_limited: "Too many sign-ins from this network just now. Please wait a minute and try again.",
  closed_beta: "Quiet sync is in a closed beta, and this account isn't on the list yet.",
};
const MESSAGES: Record<string, [string, string]> = {
  signed_out: ["ok", "You're signed out."],
  signed_out_everywhere: ["ok", "You're signed out on every device. Folders stay on each computer; sign in there to sync again."],
  session_ended: ["ok", "That device is signed out. Its folders stay on it; it syncs again once someone signs in there."],
  session_gone: ["err", "That device was signed out already."],
  deleted: ["ok", "The folder was deleted from the cloud. You can bring it back for 30 days; copies on your computers stay."],
  undeleted: ["ok", "The folder is back."],
  not_found: ["err", "That folder isn't there any more."],
  export_started: ["ok", "Your export is being prepared. This page updates by itself."],
  export_limit: ["err", "You've made several exports today. Please try again tomorrow."],
  export_gone: ["err", "That download link was used already or has expired. Make a new export."],
  reauth: ["warn", "For your safety, sign in again before deleting your account."],
  confirm_mismatch: ["err", "The email you typed doesn't match this account."],
  error: ["err", "Something went wrong. Please try again."],
};

function note(code: string | null): string {
  const m = code ? MESSAGES[code] : null;
  return m ? `<p class="note ${m[0]}">${h(m[1])}</p>` : "";
}

function home(url: URL, env: Env): Response {
  const err = url.searchParams.get("error");
  if (err === "closed_beta") return closedBeta(env);
  const next = safeNext(url.searchParams.get("next"));
  const ok = configured(env);
  const button = (ok
    ? `<a class="btn primary big" href="/auth/google?next=${encodeURIComponent(next)}">${GOOGLE}Sign in with Google</a>`
    : `<span class="btn primary big disabled">${GOOGLE}Sign in with Google</span>`)
    + (appleReady(env) ? `</p><p><a class="btn apple big" href="/auth/apple?next=${encodeURIComponent(next)}">${APPLE}Sign in with Apple</a>` : "")
    + `</p><p><a class="btn big" href="/auth/email?next=${encodeURIComponent(next)}">${EMAIL}Sign in with email</a>`;
  const msg = err && ERRORS[err] ? `<p class="note ${err === "cancelled" ? "warn" : "err"}">${h(ERRORS[err])}</p>`
    : !ok ? `<p class="note warn">${h(ERRORS.not_configured)}</p>` : note(url.searchParams.get("msg"));
  return page({ title: "Quiet", narrow: true }, `
    <h1>Your folders, on all your computers.</h1>
    <p class="lede">Sign in to open your cloud folders right here in the browser.</p>
    ${msg}
    <div class="card center"><p>${button}</p><p class="muted">By signing in you agree to the <a href="/terms">terms</a> and the <a href="/privacy">privacy policy</a>.</p></div>
    <p class="muted center">To sync, sign in from the Quiet app: Settings › Sync. <a href="https://quiet.md">Get Quiet</a></p>`);
}

/** A Google account the closed beta doesn't know yet: what that means, and another account to try. */
function closedBeta(env: Env): Response {
  const again = (configured(env) ? `<a class="btn primary big" href="/auth/google">${GOOGLE}Use another Google account</a>` : "")
    + (appleReady(env) ? `</p><p><a class="btn apple big" href="/auth/apple">${APPLE}Use another Apple ID</a>` : "")
    + `</p><p><a class="btn big" href="/auth/email">${EMAIL}Use another email</a>`;
  return page({ title: "Closed beta · Quiet", narrow: true }, `<div class="center"><div class="big-icon">${ICON}<rect x="5" y="10.5" width="14" height="9.5" rx="2"/><path d="M8 10.5V8a4 4 0 0 1 8 0v2.5"/></svg></div>
    <h1>Quiet sync is in a closed beta</h1>
    <p class="lede">${h(ERRORS.closed_beta)} The Quiet app works fully without it: your notes are files on your computer.</p></div>
    <div class="card center"><p>${again}</p><p class="muted"><a href="https://quiet.md">Get Quiet</a></p></div>`);
}

async function legal(req: Request, env: Env, title: string, body: string): Promise<Response> {
  const s = await session(req, env).catch(() => null);
  return page({ title: `${title} · Quiet`, signedIn: !!s }, `<h1>${h(title)}</h1><div class="prose">${body}</div>`);
}

async function statusPage(req: Request, env: Env): Promise<Response> {
  const [st, db] = await Promise.all([
    env.INTERNAL.status().catch(() => null),
    env.DB.prepare("SELECT 1 AS ok").first().then(() => true, () => false),
  ]);
  const up = !!st?.ok && st.value.ok && db;
  const line = (name: string, ok: boolean) => `<li><div class="grow">${h(name)}</div><span class="badge ${ok ? "ok" : "warn"}">${ok ? "Working" : "Having problems"}</span></li>`;
  const msg = st?.ok && st.value.message ? `<p class="note warn">${h(st.value.message)}</p>` : "";
  const s = await session(req, env).catch(() => null);
  return page({ title: "Status · Quiet", signedIn: !!s }, `
    <h1>${up ? "Everything is working" : "Some things aren't working"}</h1>
    <p class="lede">The state of Quiet sync right now. Your notes are always on your computers; when sync has trouble, Quiet keeps your changes and catches up later.</p>
    ${msg}
    <section class="card"><ul class="list">${line("Sync service", !!st?.ok && st.value.ok)}${line("Accounts and sign-in", db)}${line("This website", true)}</ul>
    ${st?.ok ? `<p class="muted">Protocol ${st.value.protocol}${st.value.min_app ? ` · Quiet ${h(st.value.min_app)} or newer` : ""} · checked ${time(Date.now())}</p>` : ""}</section>`,
    { "Cache-Control": "no-store" });
}

/** After the desktop's sign-in: Open Quiet (`quietmd://open`, crates/core/src/app_url.rs) brings the app forward. */
function desktopDone(url: URL): Response {
  const err = url.searchParams.get("error");
  if (err) {
    const known: Record<string, string> = { access_denied: "Signing in was cancelled.", cancelled: "Signing in was cancelled.", deleted: ERRORS.deleted, timeout: "Signing in took too long. Please try again from Quiet.", not_configured: "Sign in with Apple isn't available yet. Please sign in with Google.", closed_beta: ERRORS.closed_beta, rate_limited: ERRORS.rate_limited };
    return page({ title: "Sign-in didn't finish · Quiet", narrow: true }, `<div class="center"><div class="big-icon err">${ICON}<circle cx="12" cy="12" r="9"/><path d="M12 8v5M12 16.5v.01"/></svg></div>
      <h1>Sign-in didn't finish</h1><p class="lede">${h(known[err] ?? "Something went wrong. Go back to Quiet and try again.")}</p></div>`);
  }
  return page({ title: "Signed in · Quiet", narrow: true }, `<div class="center"><div class="big-icon">${ICON}<circle cx="12" cy="12" r="9"/><path d="m8 12.5 2.6 2.5L16 9.5"/></svg></div>
    <h1>You're signed in</h1><p class="lede">You can close this tab and go back to Quiet.</p>
    <p class="actions"><a class="btn primary lg" href="quietmd://open">Open Quiet</a></p></div>`);
}
