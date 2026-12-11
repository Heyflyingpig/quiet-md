// Signing in (docs/design/cloud-sync.md §4): the app sends Google's
// id_token, we check it against Google's keys and our client ids, find or
// make the account, and hand back a session token of our own. Only the
// token's SHA-256 is stored. The web Worker signs in through the same code
// (Internal.signIn), with the nonce it sent Google.

import { createRemoteJWKSet, jwtVerify, type JWTVerifyGetKey } from "jose";
import { LINK_HAS_ONE, LINK_IN_USE, P, type AppleSignIn, type EmailSignIn, type EmailStart, type GoogleCode, type GoogleSignIn, type LinkSignIn, type SignInMethod, type SignedIn, type User } from "../../shared/api";
import { RELAY, keep, revoke, verify, type AppleIdentity } from "./apple";
import * as email from "./email";
import type { Env } from "./env";
import { ApiError, body, fail, newId, now, sha256hex } from "./http";
import { clientIp, ipHash, limitSignIn } from "./limiter";

const CERTS = "https://www.googleapis.com/oauth2/v3/certs";
let googleKeys: JWTVerifyGetKey = createRemoteJWKSet(new URL(CERTS));
let send: typeof fetch = (input, init) => fetch(input, init);
/** For the tests: Google's keys and its token endpoint stood in for. */
export function standInGoogle(k: JWTVerifyGetKey | null, f: typeof fetch | null) {
  googleKeys = k ?? createRemoteJWKSet(new URL(CERTS));
  send = f ?? ((input, init) => fetch(input, init));
}
const DAY = 86_400_000;
/** How long a session lasts since last used, by kind (§4.2). */
/** Where the `test:` sign-in may work (with TEST_AUTH_SECRET set); never prod. */
export const TEST_ENVIRONMENTS = new Set(["staging", "dev"]);

export const LIFETIME: Record<string, number> = { app: 365 * DAY, cli: 90 * DAY, web: 30 * DAY };

/** `web`: the request came with app.quiet.md's cookie, not a bearer token. */
export interface Who { user: string; session: string; device: string; device_name: string; web: boolean }

interface Identity { subject: string; email: string; name: string; picture: string | null; quota?: number }

async function google(env: Env, token: string, nonce?: string): Promise<Identity> {
  if (env.DEV_AUTH === "1" && env.ENVIRONMENT === "dev" && token.startsWith("dev:")) {
    const email = token.slice(4);
    return { subject: `dev-${email}`, email, name: email.split("@")[0], picture: null };
  }
  const secret = env.TEST_AUTH_SECRET;
  // Only where named: an environment without ENVIRONMENT set, or with a typo in it, never takes it.
  if (secret && secret.length >= 32 && TEST_ENVIRONMENTS.has(env.ENVIRONMENT) && token.startsWith("test:")) {
    const [, given, email] = token.split(":");
    if (email && /^[^@\s]+@[^@\s]+$/.test(email) && (await sha256hex(given ?? "")) === (await sha256hex(secret)))
      // `quota-<bytes>@…` (or `quota-<bytes>+tag@…`, a new account each time) gets that much space, for testing a full account.
      return { subject: `test-${email}`, email, name: email.split("@")[0], picture: null, quota: Number(email.match(/^quota-(\d+)(?:\+[^@]*)?@/)?.[1] ?? NaN) || undefined };
    return fail("unauthorized", "bad test sign-in");
  }
  const audience = env.GOOGLE_CLIENT_IDS.split(",").map((s) => s.trim()).filter(Boolean);
  if (!audience.length) fail("unavailable", "sign-in isn't set up");
  try {
    const { payload: p } = await jwtVerify(token, googleKeys, { issuer: ["https://accounts.google.com", "accounts.google.com"], audience });
    if (p.email_verified !== true || typeof p.email !== "string" || typeof p.sub !== "string") fail("unauthorized", "the Google account's email isn't verified");
    if (nonce !== undefined && p.nonce !== nonce) fail("unauthorized", "the Google sign-in doesn't match this request");
    return { subject: p.sub!, email: p.email as string, name: typeof p.name === "string" ? p.name : "", picture: typeof p.picture === "string" ? p.picture : null };
  } catch (e) {
    if (e instanceof ApiError) throw e;
    return fail("unauthorized", "the Google sign-in couldn't be verified");
  }
}

/** What every client says when the closed beta turns a sign-in away (each in its own words and languages, the same sentence). */
export const CLOSED_BETA = "Quiet sync is in a closed beta, and this Google account isn't on the list yet.";

/** Whether `email` (Google's, verified) is on the closed beta's list, itself or by its domain. */
async function invited(env: Env, email: string): Promise<boolean> {
  const e = email.trim().toLowerCase(), domain = e.slice(e.lastIndexOf("@"));
  return !!(await env.DB.prepare("SELECT 1 FROM allowlist WHERE entry IN (?, ?) LIMIT 1").bind(e, domain).first());
}

export async function signIn(env: Env, req: Request): Promise<SignedIn> {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body<GoogleSignIn>(req);
  if (typeof b.id_token === "string" && b.id_token) return signInWith(env, b, req.headers.get(P.headers.app) ?? "", undefined, ip);
  if (b.code === undefined) fail("bad_request", "id_token");
  const t = await tradeCode(env, b);
  return signInWith(env, { ...b, id_token: t.id_token }, req.headers.get(P.headers.app) ?? "", t.nonce, ip);
}

/**
 * Google's code from the desktop app's loopback port (GoogleCode), traded here with the desktop
 * client's secret, so the app needn't reach Google's token endpoint (a proxy may let only the
 * browser through); its id token must carry the app's nonce. Without the secret it is
 * `bad_request` `code`, and the app trades it itself, as apps before 0.2.4 always did. The dev
 * and staging test sign-ins (`dev:…`, `test:…`) stand in for a code as they do for a token.
 */
async function tradeCode(env: Env, b: Partial<GoogleCode>): Promise<{ id_token: string; nonce: string | undefined }> {
  const { code, code_verifier, redirect_uri, nonce } = b;
  if (typeof code !== "string" || !code) return fail("bad_request", "code");
  if (code.startsWith("dev:") || code.startsWith("test:")) return { id_token: code, nonce: undefined };
  if (typeof code_verifier !== "string" || typeof nonce !== "string" || !nonce || typeof redirect_uri !== "string") return fail("bad_request", "code");
  // The desktop client's loopback, never anywhere else: this is no general trading post for codes.
  if (!/^http:\/\/127\.0\.0\.1:\d{1,5}$/.test(redirect_uri)) return fail("bad_request", "redirect_uri");
  if (!env.GOOGLE_DESKTOP_CLIENT_ID || !env.GOOGLE_DESKTOP_CLIENT_SECRET) return fail("bad_request", "code");
  let r: Response;
  try {
    r = await send("https://oauth2.googleapis.com/token", {
      method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ code, client_id: env.GOOGLE_DESKTOP_CLIENT_ID, client_secret: env.GOOGLE_DESKTOP_CLIENT_SECRET, redirect_uri, grant_type: "authorization_code", code_verifier }),
    });
  } catch {
    return fail("unavailable", "Google couldn't be reached");
  }
  const tok = (await r.json().catch(() => ({}))) as { id_token?: unknown; error?: unknown };
  if (!r.ok || typeof tok.id_token !== "string") return fail("unauthorized", `Google refused the sign-in: ${typeof tok.error === "string" ? tok.error : r.status}`);
  return { id_token: tok.id_token as string, nonce };
}

/** Finds or makes the account behind a Google id_token and opens a session of the platform's kind. */
export async function signInWith(env: Env, b: GoogleSignIn, appVersion: string, nonce?: string, ip: string | null = null): Promise<SignedIn> {
  // Google's tokens are taken only with a verified email (google()), so a new Google identity may join.
  return open(env, "google", { ...(await google(env, b.id_token ?? "", nonce)), join: true }, b, appVersion, ip);
}

/** `POST /v1/auth/apple` (apple.ts): Apple's token checked, then as for Google; the authorization code traded and kept for revoking. */
export async function signInApple(env: Env, req: Request): Promise<SignedIn> {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body<AppleSignIn>(req);
  return signInAppleWith(env, b, req.headers.get(P.headers.app) ?? "", ip);
}

/** Apple's identity behind `b` (apple.ts), or the staging tests' `test:<secret>:<email>` (a verified email), as for Google. */
async function apple(env: Env, b: Pick<AppleSignIn, "identity_token" | "nonce">): Promise<AppleIdentity> {
  const secret = env.TEST_AUTH_SECRET;
  if (secret && secret.length >= 32 && TEST_ENVIRONMENTS.has(env.ENVIRONMENT) && typeof b.identity_token === "string" && b.identity_token.startsWith("test:")) {
    const [, given, email] = b.identity_token.split(":");
    if (!email || !/^[^@\s]+@[^@\s]+$/.test(email) || (await sha256hex(given ?? "")) !== (await sha256hex(secret))) fail("unauthorized", "bad test sign-in");
    return { subject: `test-${email}`, email, verified: true, client: "test" };
  }
  return verify(env, b as AppleSignIn);
}

/** Signing in with Apple, from the app (`POST /v1/auth/apple`) or the web Worker (Internal, after Apple's form post). */
export async function signInAppleWith(env: Env, b: AppleSignIn, appVersion: string, ip: string | null): Promise<SignedIn> {
  const id = await apple(env, b);
  const name = typeof b.name === "string" ? b.name.trim().slice(0, 200) : "";
  const signed = await open(env, "apple", { subject: id.subject, email: id.email, name: name || id.email.split("@")[0], picture: null, join: id.verified && !!id.email && !RELAY.test(id.email) }, b, appVersion, ip);
  await keep(env, signed.user.id, id, b.authorization_code);
  return signed;
}

/** `POST /v1/auth/email/start` (email.ts): a code to the address, the same answer whoever it belongs to. */
export async function emailStart(env: Env, req: Request) {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body<EmailStart>(req);
  return email.start(env, email.normalize(b?.email), ip);
}

/** `POST /v1/auth/email/verify`: the code back, then as for Google. */
export async function signInEmail(env: Env, req: Request): Promise<SignedIn> {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body<EmailSignIn>(req);
  return signInEmailWith(env, b, req.headers.get(P.headers.app) ?? "", ip);
}

/**
 * Signing in with an email code, from the app or the web Worker. The address is proved by the code,
 * so it joins the account that already has it (signed in with Google or Apple before) as theirs do.
 */
export async function signInEmailWith(env: Env, b: Pick<EmailSignIn, "email" | "code"> & { device_id?: unknown; device_name?: unknown; platform?: unknown }, appVersion: string, ip: string | null): Promise<SignedIn> {
  const e = email.normalize(b?.email);
  await email.check(env, e, b.code);
  return open(env, "email", { subject: e, email: e, name: e.split("@")[0], picture: null, join: true }, b, appVersion, ip);
}

/**
 * Finds or makes the account behind a provider's identity and opens a session of the platform's kind.
 * `join`: the provider vouches for the email (Google's, Apple's verified and not its relay, a code sent to it), so a new
 * identity joins the account that already has that address instead of making a second one, but only
 * an account without an identity of the same provider: a recycled address never takes over another's.
 */
async function open(env: Env, provider: Provider, id: Identity & { join?: boolean }, b: { device_id?: unknown; device_name?: unknown; platform?: unknown }, appVersion: string, ip: string | null): Promise<SignedIn> {
  const t = now();
  let row = await env.DB.prepare("SELECT u.* FROM identities i JOIN users u ON u.id = i.user_id WHERE i.provider = ? AND i.subject = ?").bind(provider, id.subject).first<any>();
  if (row?.deleted_at) fail("forbidden", "this account is being deleted");
  if (!row && id.join) {
    row = await env.DB.prepare("SELECT * FROM users u WHERE lower(u.email) = ? AND u.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM identities i WHERE i.user_id = u.id AND i.provider = ?) ORDER BY u.created_at LIMIT 1").bind(id.email.toLowerCase(), provider).first<any>();
    if (row) await env.DB.prepare("INSERT INTO identities (provider, subject, user_id, email, created_at) VALUES (?, ?, ?, ?, ?)").bind(provider, id.subject, row.id, id.email, t).run();
  }
  if (!row) {
    // Apple shares the email only the first time the app is authorized: without it (an account deleted here meanwhile) there is nothing to make one with.
    if (!id.email) fail("bad_request", "Apple didn't share an email: remove Quiet under Settings › Apple Account › Sign in with Apple, then sign in again");
    // The closed beta: a new account only for someone on the list (existing ones keep working).
    if (env.SIGNUP !== "open" && !(await invited(env, id.email))) fail("closed_beta", CLOSED_BETA);
    const uid = newId("u_");
    const quota = id.quota ?? P.quota_bytes;
    if (quota !== P.quota_bytes) await env.ACCOUNT.get(env.ACCOUNT.idFromName(uid)).setQuota(quota);
    await env.DB.batch([
      env.DB.prepare("INSERT INTO users (id, email, name, picture, quota_bytes, created_at) VALUES (?, ?, ?, ?, ?, ?)").bind(uid, id.email, id.name, id.picture, quota, t),
      env.DB.prepare("INSERT INTO identities (provider, subject, user_id, email, created_at) VALUES (?, ?, ?, ?, ?)").bind(provider, id.subject, uid, id.email, t),
    ]);
    row = { id: uid, email: id.email, name: id.name, picture: id.picture, plan: "beta" };
  } else if (provider === "google" && (row.email !== id.email || row.name !== id.name || row.picture !== id.picture)) {
    // Google's profile is the account's; Apple's (often a relay address, a name only once) never overwrites it.
    await env.DB.prepare("UPDATE users SET email = ?, name = ?, picture = ? WHERE id = ?").bind(id.email, id.name, id.picture, row.id).run();
    row = { ...row, email: id.email, name: id.name, picture: id.picture };
  }
  return newSession(env, row, b, appVersion, ip, provider === "google" ? "" : ` ${provider}`);
}

/** A new session for `row` (an account), of the platform's kind; `how` goes after the kind in the audit log. */
export async function newSession(env: Env, row: { id: string; email: string; name: string; picture: string | null; plan?: string }, b: { device_id?: unknown; device_name?: unknown; platform?: unknown }, appVersion: string, ip: string | null, how: string): Promise<SignedIn> {
  const t = now();
  const kind = b.platform === "cli" ? "cli" : b.platform === "web" ? "web" : "app";
  const token = `qs_${newId("")}${newId("")}`;
  await env.DB.batch([
    env.DB.prepare("INSERT INTO sessions (token_hash, user_id, kind, device_id, device_name, platform, app_version, created_at, last_seen, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
      .bind(await sha256hex(token), row.id, kind, String(b.device_id ?? ""), String(b.device_name ?? "").slice(0, 200), String(b.platform ?? ""), appVersion.slice(0, 100), t, t, t + LIFETIME[kind]),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, ip_hash, time) VALUES (?, 'sign_in', ?, ?, ?)").bind(row.id, `${kind}${how}`, ip ? await ipHash(ip) : null, t),
  ]);
  const user: User = { id: row.id, email: row.email, name: row.name, picture: row.picture, plan: row.plan ?? "beta" };
  return { token, user };
}

type Provider = SignInMethod["provider"];
const PROVIDERS: readonly string[] = ["google", "apple", "email"];

/** The ways to sign in to `user` (`Me.sign_ins`), Google first. */
export async function signInsOf(env: Env, user: string): Promise<SignInMethod[]> {
  const rows = (await env.DB.prepare("SELECT provider, email FROM identities WHERE user_id = ? ORDER BY provider = 'google' DESC, created_at").bind(user).all<{ provider: string; email: string | null }>()).results;
  return rows.filter((r) => PROVIDERS.includes(r.provider)).map((r) => ({ provider: r.provider as Provider, email: r.email ?? "" }));
}


/**
 * `POST /v1/me/sign-ins` (`LinkSignIn`): another way to sign in to `user`, proved as a sign-in is. One of each provider:
 * an account with a Google sign-in takes no second. An identity already on another account moves here only when that
 * account has nothing in it (no folder, kept or deleted, no bytes): it is then deleted, its sign-ins ended; with
 * folders it is refused, nothing is merged. `nonce`: the one the web Worker sent Google.
 */
export async function link(env: Env, user: string, b: LinkSignIn, nonce?: string): Promise<SignInMethod[]> {
  if (!PROVIDERS.includes(b?.provider)) fail("bad_request", "provider");
  const provider = b.provider;
  let subject: string, address: string, appleId: AppleIdentity | null = null;
  if (b.provider === "google") {
    if (typeof b.id_token === "string" && b.id_token) {
      ({ subject, email: address } = await google(env, b.id_token, nonce ?? (typeof b.nonce === "string" ? b.nonce : undefined)));
    } else {
      if (b.code === undefined) fail("bad_request", "id_token");
      const t = await tradeCode(env, b);
      ({ subject, email: address } = await google(env, t.id_token, t.nonce));
    }
  } else if (b.provider === "email") {
    subject = address = email.normalize(b.email);
    await email.check(env, address, b.code);
  } else {
    appleId = await apple(env, b);
    ({ subject, email: address } = appleId);
  }
  const t = now();
  const owner = await env.DB.prepare("SELECT user_id FROM identities WHERE provider = ? AND subject = ?").bind(provider, subject).first<{ user_id: string }>();
  if (owner?.user_id !== user) {
    const mine = await env.DB.prepare("SELECT 1 FROM identities WHERE user_id = ? AND provider = ?").bind(user, provider).first();
    if (mine) fail("forbidden", LINK_HAS_ONE);
    if (owner) {
      const other = owner.user_id;
      const used = await env.DB.prepare("SELECT 1 FROM libraries WHERE user_id = ? LIMIT 1").bind(other).first();
      const usage = await env.ACCOUNT.get(env.ACCOUNT.idFromName(other)).usage();
      if (used || usage.current > 0 || usage.history > 0)
        fail("forbidden", LINK_IN_USE);
      // The empty account it made goes; what it signed in with comes here, except a provider this one has already.
      const have = "SELECT provider FROM identities WHERE user_id = ?";
      await env.DB.batch([
        env.DB.prepare(`UPDATE apple_tokens SET user_id = ? WHERE user_id = ? AND subject IN (SELECT subject FROM identities WHERE user_id = ? AND provider = 'apple') AND 'apple' NOT IN (${have})`).bind(user, other, other, user),
        env.DB.prepare(`UPDATE identities SET user_id = ? WHERE user_id = ? AND provider NOT IN (${have})`).bind(user, other, user),
        env.DB.prepare("DELETE FROM identities WHERE user_id = ?").bind(other),
        env.DB.prepare("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL").bind(t, other),
        env.DB.prepare("UPDATE users SET deleted_at = ? WHERE id = ?").bind(t, other),
      ]);
    } else {
      await env.DB.prepare("INSERT INTO identities (provider, subject, user_id, email, created_at) VALUES (?, ?, ?, ?, ?)").bind(provider, subject, user, address, t).run();
    }
    await env.DB.prepare("INSERT INTO audit (user_id, kind, detail, ip_hash, time) VALUES (?, 'link', ?, NULL, ?)").bind(user, owner ? `${provider} (from an empty account)` : provider, t).run();
  }
  if (appleId && b.provider === "apple") await keep(env, user, appleId, b.authorization_code);
  return signInsOf(env, user);
}

/** `DELETE /v1/me/sign-ins/:provider`: that way to sign in taken away (Apple's authorization revoked there too); never the last one. */
export async function unlink(env: Env, user: string, provider: string): Promise<SignInMethod[]> {
  if (!PROVIDERS.includes(provider)) fail("bad_request", "provider");
  const all = await signInsOf(env, user);
  if (!all.some((s) => s.provider === provider)) return all;
  if (all.length < 2) fail("forbidden", "this is the only way to sign in to this account; add another first");
  if (provider === "apple") await revoke(env, user);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM identities WHERE user_id = ? AND provider = ?").bind(user, provider),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, ip_hash, time) VALUES (?, 'unlink', ?, NULL, ?)").bind(user, provider, now()),
  ]);
  return signInsOf(env, user);
}

/** app.quiet.md's session cookie (cloud/web), which the web client's requests carry. */
export const WEB_COOKIE = "__Host-quiet_session";

/**
 * The web client's session (docs/design/cloud-sync.md §12): app.quiet.md
 * passes its own `/v1/*` requests here unchanged (a service binding), so
 * they keep app.quiet.md's address and its HttpOnly cookie. Only for those,
 * and only when they come from a page of that site: a change (and a
 * WebSocket, which browsers open with an Origin) must name it as its Origin;
 * a plain read may go without one (SameSite=Lax keeps other sites' requests
 * from carrying the cookie, and none of them can set the protocol header).
 */
function webToken(env: Env, req: Request): string | null {
  if (!env.PUBLIC_WEB) return null;
  const url = new URL(req.url);
  if (url.origin !== env.PUBLIC_WEB) return null;
  const origin = req.headers.get("Origin");
  const read = (req.method === "GET" || req.method === "HEAD") && req.headers.get("Upgrade")?.toLowerCase() !== "websocket";
  // A read without an Origin (a same-origin GET carries none) is taken only when the browser
  // doesn't say it came from elsewhere: a link or a form on another site is Sec-Fetch-Site cross-site.
  const site = req.headers.get("Sec-Fetch-Site");
  if (origin ? origin !== env.PUBLIC_WEB : read ? site !== null && site !== "same-origin" && site !== "none" : site !== "same-origin") return null;
  for (const part of (req.headers.get("Cookie") ?? "").split(";")) {
    const i = part.indexOf("=");
    if (i > 0 && part.slice(0, i).trim() === WEB_COOKIE) return part.slice(i + 1).trim().match(/^qs_[a-z2-7]{20,80}$/)?.[0] ?? null;
  }
  return null;
}

/**
 * A self-hosted server's web client (on app.quiet.md, another origin) can't set headers on a
 * WebSocket: it offers the subprotocols `quiet` and `bearer.<token>`, and the server answers `quiet`.
 */
function socketBearer(req: Request): string | undefined {
  if (req.headers.get("Upgrade")?.toLowerCase() !== "websocket") return undefined;
  for (const p of (req.headers.get("Sec-WebSocket-Protocol") ?? "").split(",")) {
    const m = p.trim().match(/^bearer\.(qs_[a-z2-7]{20,80})$/);
    if (m) return m[1];
  }
  return undefined;
}

/** Which browser a web session's request comes from: one web session may sync in several tabs over time, each browser a device of its own. */
function webDevice(req: Request): string {
  const d = req.headers.get("Quiet-Device") ?? new URL(req.url).searchParams.get("device") ?? "";
  return /^[A-Za-z0-9-]{8,64}$/.test(d) ? d : "web";
}

/**
 * How stale a session's `last_seen` (设置 › 同步's 上次使用) may get before a request writes it again,
 * with its expiry slid forward. Once an hour, a device syncing every few minutes (the CLI's
 * `sync now`) kept showing the time it signed in.
 */
const SEEN_EVERY = 60_000;

/** The session behind `Authorization: Bearer` (or the web client's cookie), its expiry slid forward (at most once a minute, `SEEN_EVERY`). */
export async function authenticate(env: Env, req: Request, ctx: ExecutionContext): Promise<Who> {
  const bearer = req.headers.get("Authorization")?.match(/^Bearer (qs_[a-z2-7]+)$/)?.[1] ?? (env.MODE === "selfhost" ? socketBearer(req) : undefined);
  const web = bearer ? null : webToken(env, req);
  const token = bearer ?? web;
  if (!token) return fail("unauthorized", "sign in");
  const hash = await sha256hex(token);
  const s = await env.DB.prepare("SELECT s.user_id, s.kind, s.device_id, s.device_name, s.last_seen, s.expires_at, s.revoked_at, u.deleted_at FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ?").bind(hash).first<any>();
  const t = now();
  if (!s || s.revoked_at || s.deleted_at || s.expires_at < t || (web && s.kind !== "web")) return fail("unauthorized", "the sign-in ran out; sign in again");
  if (t - s.last_seen > SEEN_EVERY) {
    ctx.waitUntil(env.DB.prepare("UPDATE sessions SET last_seen = ?, expires_at = ? WHERE token_hash = ?").bind(t, t + LIFETIME[s.kind as string], hash).run());
  }
  const device = web ? webDevice(req) : s.device_id;
  // A browser signs in before its worker has a device id: the first request that names one keeps
  // it on the session, so removing that device from end-to-end encryption can sign it out (§6.6).
  if (web && !s.device_id && device !== "web") ctx.waitUntil(env.DB.prepare("UPDATE sessions SET device_id = ? WHERE token_hash = ? AND device_id = ''").bind(device, hash).run());
  return { user: s.user_id, session: hash, device, device_name: s.device_name ?? "", web: !!web };
}
