// A sync server on someone's own Cloudflare account (docs/design/cloud-self-host.md),
// `MODE=selfhost`: one person, no Google, no Apple, no Quiet account. A device
// shows the server key (or a one-time pairing code another device made) once
// and gets a session like any other; from then on everything is the service's
// own code under one user id, `u_owner`.
//
// Here: the key and pairing codes (`POST /v1/auth/pair`, `/v1/pair`,
// `/v1/selfhost/key`), the server's part of `/v1/status`, D1 migrating itself
// (the SQL is in migrations.gen.ts), the hourly work without a Cron, CORS for
// the web client, and the two pages a browser may land on (`/`, `/pair`).

import { P, type NewKey, type PairCode, type PairSignIn, type ServerInfo, type SignedIn } from "../../shared/api";
import { newSession } from "./auth";
import { isDoBucket } from "./blobs";
import type { Env } from "./env";
import { body, fail, newId, now, sha256hex } from "./http";
import { clientIp, limitSignIn } from "./limiter";
import { MIGRATIONS } from "./migrations.gen";

export const OWNER = "u_owner";
/** A key someone typed when deploying is refused below this (they're told why). */
export const MIN_KEY = 16;
const PAIR_MINUTES = 10;
/** Under the free plan's Durable Objects storage (5 GB) / R2 (10 GB), so nobody is billed by surprise. */
export const DEFAULT_QUOTA = { do: 4 * 1024 ** 3, r2: 9 * 1024 ** 3 };

export const selfhost = (env: Env) => env.MODE === "selfhost";

/** `qk_` and 52 base32 characters: 256 random bits. */
export const newKey = () => `qk_${newId("")}${newId("")}`.slice(0, 55);

// ---- D1 migrating itself ----

let migrated: Promise<void> | null = null;

/** Applies the migrations D1 hasn't had, once per isolate; wrangler's own table, so either may run them. */
export function migrate(env: Env): Promise<void> {
  migrated ??= run(env).catch((e) => { migrated = null; throw e; });
  return migrated;
}

/** The statements of a migration file: comments gone, split at `;` ending a line. */
export function statements(sql: string): string[] {
  return sql.split("\n").map((l) => l.replace(/--.*$/, "")).join("\n").split(/;\s*(?:\n|$)/).map((s) => s.trim()).filter(Boolean);
}

async function applied(env: Env): Promise<Set<string>> {
  const read = async () => new Set((await env.DB.prepare("SELECT name FROM d1_migrations").all<{ name: string }>()).results.map((r) => r.name));
  // Read first: one round trip on every isolate's first request but the very first's.
  try { return await read(); } catch {
    await env.DB.prepare("CREATE TABLE IF NOT EXISTS d1_migrations (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE, applied_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP)").run();
    return read();
  }
}

async function run(env: Env) {
  for (let tries = 0; ; tries++) {
    const done = await applied(env);
    const todo = MIGRATIONS.filter((m) => !done.has(m.name));
    if (!todo.length) return;
    try {
      // One migration, one transaction (a batch): applied whole and recorded, or not at all.
      for (const m of todo) await env.DB.batch([...statements(m.sql).map((s) => env.DB.prepare(s)), env.DB.prepare("INSERT INTO d1_migrations (name) VALUES (?)").bind(m.name)]);
      return;
    } catch (e) {
      // Another isolate got there first: read again.
      if (tries >= 2) throw e;
    }
  }
}

// ---- the key ----

async function setting(env: Env, k: string): Promise<string | null> {
  return (await env.DB.prepare("SELECT v FROM selfhost WHERE k = ?").bind(k).first<{ v: string }>())?.v ?? null;
}

/** Which key the server goes by: one set from the app (D1) first, else QUIET_KEY. */
export async function keyState(env: Env): Promise<{ hash: string | null; state: ServerInfo["key"] }> {
  // Before the first migration (a status that didn't wait for it) there is no table, and no key set from the app.
  // Only that: any other failure must not fall back to QUIET_KEY, which a new key replaced.
  const hash = await setting(env, "key_hash").catch((e) => { if (/no such table/i.test(String(e))) return null; throw e; });
  if (hash) return { hash, state: "set" };
  const k = env.QUIET_KEY?.trim();
  if (!k) return { hash: null, state: "missing" };
  if (k.length < MIN_KEY) return { hash: null, state: "weak" };
  return { hash: await sha256hex(k), state: "set" };
}

/** Same length strings compared without stopping at the first difference. */
function same(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let d = 0;
  for (let i = 0; i < a.length; i++) d |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return d === 0;
}

/** Replaces the key (the old one, QUIET_KEY too, stops working at once); returns the new one, shown once. */
export async function setKey(env: Env, key: string, by: string) {
  const t = now();
  await env.DB.batch([
    env.DB.prepare("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_hash', ?)").bind(await sha256hex(key)),
    env.DB.prepare("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_set_at', ?)").bind(String(t)),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'key', ?, ?)").bind(OWNER, by, t),
  ]);
}

/** The one account, made the first time a device pairs. */
async function owner(env: Env) {
  let u = await env.DB.prepare("SELECT id, email, name, picture, plan FROM users WHERE id = ?").bind(OWNER).first<any>();
  if (!u) {
    await env.DB.prepare("INSERT OR IGNORE INTO users (id, email, name, picture, plan, quota_bytes, created_at) VALUES (?, '', 'Quiet', NULL, 'self', ?, ?)").bind(OWNER, quota(env), now()).run();
    u = await env.DB.prepare("SELECT id, email, name, picture, plan FROM users WHERE id = ?").bind(OWNER).first<any>();
  }
  return u as { id: string; email: string; name: string; picture: string | null; plan: string };
}

export function storage(env: Env): ServerInfo["storage"] { return !env.OBJECTS || isDoBucket(env.OBJECTS) ? "do" : "r2"; }

export function quota(env: Env): number {
  const q = Number(env.QUOTA_BYTES);
  return Number.isSafeInteger(q) && q > 0 ? q : DEFAULT_QUOTA[storage(env)];
}

/** `POST /v1/auth/pair`: the server key or a pairing code for a session of this device. */
export async function pair(env: Env, req: Request): Promise<SignedIn> {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body<PairSignIn>(req);
  const secret = typeof b?.secret === "string" ? b.secret.trim() : "";
  if (!secret || secret.length > 200) fail("bad_request", "secret");
  const app = req.headers.get(P.headers.app) ?? "";
  if (secret.startsWith("qp_")) {
    const hash = await sha256hex(secret), t = now();
    // Used once: whoever marks it first has it.
    const r = await env.DB.prepare("UPDATE pair_codes SET used_at = ? WHERE hash = ? AND used_at IS NULL AND expires_at > ?").bind(t, hash, t).run();
    if (r.meta.changes !== 1) fail("unauthorized", "this pairing code was used already or has expired; make a new one on a device that's connected");
    return newSession(env, await owner(env), b, app, ip, " pair");
  }
  const k = await keyState(env);
  if (k.state === "weak") fail("forbidden", `the server's key (QUIET_KEY) is shorter than ${MIN_KEY} characters; set a longer one in Cloudflare and try again`);
  if (!k.hash) fail("forbidden", "the server has no key yet: set QUIET_KEY in Cloudflare (Workers › quiet-sync › Settings › Variables and Secrets)");
  if (!same(await sha256hex(secret), k.hash!)) fail("unauthorized", "that isn't this server's key");
  return newSession(env, await owner(env), b, app, ip, " key");
}

/** `POST /v1/pair`: a one-time code for another device, from one that's connected. */
export async function pairCode(env: Env, base: string, session: string): Promise<PairCode> {
  const code = `qp_${newId("")}`, t = now(), expires = t + PAIR_MINUTES * 60_000;
  await env.DB.batch([
    env.DB.prepare("DELETE FROM pair_codes WHERE expires_at < ?").bind(t - 86_400_000),
    env.DB.prepare("INSERT INTO pair_codes (hash, created_at, expires_at, by_session) VALUES (?, ?, ?, ?)").bind(await sha256hex(code), t, expires, session.slice(0, 16)),
  ]);
  return { code, link: `${base}/pair#${code}`, expires };
}

/** `POST /v1/selfhost/key`: a new key from a connected device. */
export async function rotate(env: Env, base: string): Promise<NewKey> {
  const key = newKey();
  await setKey(env, key, "rotated");
  return { key, link: `${base}/pair#${key}` };
}

export async function info(env: Env): Promise<ServerInfo> {
  return { version: env.SERVER_VERSION ?? "dev", storage: storage(env), region: env.LOCATION_HINT || "auto", key: (await keyState(env)).state, quota: quota(env) };
}

// ---- hourly work without a Cron ----

let lastDue = 0;
/** What the hourly Cron hands out, run at most hourly from requests instead (a free account's five Crons may be taken). */
export function lazyDue(env: Env, ctx: ExecutionContext, due: (env: Env) => Promise<void>) {
  const t = now();
  if (t - lastDue < 3_600_000) return;
  lastDue = t;
  ctx.waitUntil(due(env).catch((e) => console.error("due", e)));
}

// ---- CORS (the web client on app.quiet.md) ----

export function allowedOrigin(env: Env, req: Request): string | null {
  const o = req.headers.get("Origin");
  if (!o) return null;
  const list = (env.ALLOWED_ORIGINS ?? "https://app.quiet.md").split(",").map((s) => s.trim().replace(/\/$/, "")).filter(Boolean);
  return list.includes(o) ? o : null;
}

const CORS_HEADERS = "Authorization, Content-Type, Quiet-Protocol, Quiet-App, Quiet-Object, Quiet-Device";

export function preflight(env: Env, req: Request): Response {
  const o = allowedOrigin(env, req);
  if (!o) return new Response(null, { status: 403 });
  return new Response(null, { status: 204, headers: { "Access-Control-Allow-Origin": o, "Access-Control-Allow-Methods": "GET, POST, PUT, PATCH, DELETE", "Access-Control-Allow-Headers": CORS_HEADERS, "Access-Control-Max-Age": "86400", Vary: "Origin" } });
}

export function withCors(env: Env, req: Request, r: Response): Response {
  const o = allowedOrigin(env, req);
  if (!o || r.status === 101) return r;
  const h = new Headers(r.headers);
  h.set("Access-Control-Allow-Origin", o);
  h.set("Access-Control-Expose-Headers", "Quiet-Object, Retry-After");
  h.append("Vary", "Origin");
  return new Response(r.body, { status: r.status, statusText: r.statusText, headers: h });
}

// ---- pages ----

const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

/** The page's language: Chinese when the browser asks for it first, else English. */
const zh = (req: Request) => /^zh/i.test((req.headers.get("Accept-Language") ?? "").trim());
const tr = (req: Request, z: string, e: string) => zh(req) ? z : e;

function page(req: Request, title: string, inner: string, status = 200, script = ""): Response {
  // A page's own script, if any, runs by a nonce made for this response; nothing else runs.
  const nonce = script ? crypto.randomUUID().replace(/-/g, "") : "";
  const html = `<!doctype html><html lang="${zh(req) ? "zh-CN" : "en"}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${esc(title)}</title>
<style>body{font:15px/1.6 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC",system-ui,sans-serif;max-width:560px;margin:56px auto;padding:0 20px;color:#1f2329;background:#fff}h1{font-size:22px;margin:0 0 6px}p{margin:10px 0}.muted{color:#646a73}code{font:13px ui-monospace,Menlo,monospace;background:#f2f3f5;padding:1px 5px;border-radius:4px}.link{display:block;user-select:all;word-break:break-all;padding:10px 12px;margin:12px 0}dl{display:grid;grid-template-columns:auto 1fr;gap:4px 16px;margin:18px 0}dt{color:#646a73}dd{margin:0}.bad{color:#d83931}.btn{display:inline-block;font:inherit;font-weight:600;color:#fff;background:#1f2329;border:0;border-radius:8px;padding:10px 18px;text-decoration:none;cursor:pointer}input{font:13px ui-monospace,Menlo,monospace;width:100%;box-sizing:border-box;padding:8px 10px;border:1px solid #d0d3d6;border-radius:6px;margin:6px 0 10px}ol{padding-left:20px}@media(prefers-color-scheme:dark){body{background:#1b1b1f;color:#e6e6e6}.muted,dt{color:#9a9ca3}code{background:#2a2b30}.btn{background:#e6e6e6;color:#1b1b1f}input{background:#2a2b30;color:#e6e6e6;border-color:#3a3b40}}</style></head><body>${inner}${script ? `<script nonce="${nonce}">${script}</script>` : ""}</body></html>`;
  return new Response(html, { status, headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", "Content-Security-Policy": `default-src 'none'; style-src 'unsafe-inline';${script ? ` script-src 'nonce-${nonce}';` : ""} frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, "Referrer-Policy": "no-referrer", "X-Frame-Options": "DENY" } });
}

/** How long after a deployment with no key its page may set it up: whoever opens it first does, so not for long. */
export const CLAIM_MINUTES = 60;

/** A deployment with no key, recent enough that its own page may make one (`POST /setup`). */
export function claimOpen(env: Env, t = Date.now()): boolean {
  const at = Date.parse(env.CF_VERSION_METADATA?.timestamp ?? "");
  return Number.isFinite(at) && t - at >= -60_000 && t - at < CLAIM_MINUTES * 60_000;
}

/** The link that opens Quiet on it, as the app makes it (`Connection::app_link`). */
export const appLink = (link: string) => `quietmd://open?view=sync&connect=${encodeURIComponent(link)}`;

/** A connection link, once, with the button that opens Quiet on it. */
function linkPage(req: Request, base: string, key: string, fresh: boolean): Response {
  const link = `${base}/pair#${key}`;
  return page(req, tr(req, "连接到 Quiet", "Connect Quiet"), `<h1>${fresh ? tr(req, "服务器设置好了", "Your server is ready") : tr(req, "连接链接", "Connection link")}</h1>
<p>${tr(req, "在装了 Quiet 的电脑上点下面的按钮，Quiet 会问「连接到这台服务器？」，点「连接」。", "On a computer with Quiet, click the button; Quiet asks whether to connect to this server: choose Connect.")}</p>
<p><a class="btn" href="${esc(appLink(link))}">${tr(req, "在 Quiet 中打开", "Open in Quiet")}</a></p>
<p class="muted">${tr(req, "按钮没反应，就复制下面这行，粘贴到 Quiet 的「设置 › 同步 › 自己的服务器 › 连接已有的服务器」：", "If nothing happens, copy this line and paste it in Quiet: Settings › Sync › Your own server › Connect to a server you have.")}</p>
<code class="link">${esc(link)}</code>
<p class="muted">${tr(req, "这个链接就是服务器的钥匙，只用在你自己的设备上。关掉这页后它不会再显示：手机和别的电脑，在已经连上的电脑上点「添加设备」扫码就行。还没装 Quiet？到 <a href=\"https://quiet.md\">quiet.md</a> 下载。", "This link is the server's key: use it only on your own devices. It isn't shown again once you close this page; to add a phone or another computer, choose Add Device on one that's connected and scan its code. No Quiet yet? Get it at <a href=\"https://quiet.md\">quiet.md</a>.")}</p>`);
}

/** `/`: what this is, and how to connect (setting the server up first, right after a deploy with no key). */
export async function home(env: Env, base: string, req: Request): Promise<Response> {
  const s = await info(env);
  const t = (z: string, e: string) => tr(req, z, e);
  const about = `<h1>${t("Quiet 同步服务器", "Quiet sync server")}</h1><p class="muted">${t("这是你自己的 <a href=\"https://quiet.md\">Quiet</a> 同步服务，在你的 Cloudflare 账号里。笔记通过它在你的设备之间同步，没有账号要登录。", "Your own sync service for <a href=\"https://quiet.md\">Quiet</a>, on your Cloudflare account. Notes sync through here between your devices; there is no account to sign in to.")}</p>`;
  const details = `<dl><dt>${t("地址", "Address")}</dt><dd><code>${esc(base)}</code></dd><dt>${t("版本", "Version")}</dt><dd>${esc(s.version)}</dd><dt>${t("存储", "Storage")}</dt><dd>${s.storage === "r2" ? "R2" : "Durable Objects"}${t("，上限 ", ", up to ")}${(s.quota / 1024 ** 3).toFixed(0)} GB</dd></dl>`;
  if (s.key === "missing" && claimOpen(env)) return page(req, t("设置 Quiet 同步服务器", "Set up your Quiet sync server"), `${about}
<p>${t("部署好了，还差一步：生成服务器的钥匙。点下面的按钮，然后在 Quiet 里连接。", "It's deployed; one step left: make the server's key. Click the button, then connect in Quiet.")}</p>
<form method="post" action="/setup"><button class="btn" type="submit">${t("设置这台服务器", "Set up this server")}</button></form>
<p class="muted">${t(`部署后 ${CLAIM_MINUTES} 分钟内、第一个点这个按钮的人拿到钥匙，所以现在就点。`, `The first person to click this within ${CLAIM_MINUTES} minutes of the deploy gets the key, so do it now.`)}</p>${details}`);
  if (s.key === "missing") return page(req, t("Quiet 同步服务器", "Quiet sync server"), `${about}
<p class="bad">${t("这台服务器还没有钥匙，网页设置的时间（部署后一小时）已经过了。", "This server has no key yet, and the time to set it up here (an hour after the deploy) has passed.")}</p>
<ol><li>${t("在 Cloudflare 打开「Workers 和 Pages › quiet-sync › 设置 › 变量和机密」，添加一个机密 <code>QUIET_KEY</code>，值是任意 16 位以上的字符串，保存。", "In Cloudflare, open Workers & Pages › quiet-sync › Settings › Variables and Secrets, add a secret <code>QUIET_KEY</code> with any 16 or more characters, and save.")}</li><li>${t("回到这页，在下面填同一个值。", "Come back here and enter the same value below.")}</li></ol>${keyForm(req)}${details}`);
  if (s.key === "weak") return page(req, t("Quiet 同步服务器", "Quiet sync server"), `${about}<p class="bad">${t(`机密 QUIET_KEY 太短，至少要 ${MIN_KEY} 个字符：在 Cloudflare 里改长一点再回来。`, `The secret QUIET_KEY is too short (${MIN_KEY}+ characters): make it longer in Cloudflare, then come back.`)}</p>${details}`);
  return page(req, t("Quiet 同步服务器", "Quiet sync server"), `${about}
<p><b>${t("连接设备：", "Connect a device:")}</b>${t("在已经连上的设备上点「设置 › 同步 › 添加设备」，扫码或者复制链接。部署时自己设了 QUIET_KEY 的，在下面填它，得到连接链接。", "on a device that's connected, choose Settings › Sync › Add Device and scan its code or copy its link. If you set QUIET_KEY when deploying, enter it below for a connection link.")}</p>${keyForm(req)}${details}
<p class="muted">${t(`没有已连接的设备、链接也没存？在电脑上的 Quiet 里打开「设置 › 同步 › 自己的服务器」，粘贴这个地址（<code>${esc(base)}</code>），点「用 Cloudflare 找回…」：用部署它的 Cloudflare 账号生成一把新钥匙并连上。也可以在 Cloudflare 里设一个新的 QUIET_KEY，并在 D1 数据库 quiet-sync 上执行 <code>DELETE FROM selfhost WHERE k = 'key_hash'</code>。`, `No device connected and no link kept? In Quiet on a computer, open Settings › Sync › Your own server, paste this address (<code>${esc(base)}</code>) and choose Find with Cloudflare…: a new key is made with the Cloudflare account it runs on, and the computer connects. Or set a new QUIET_KEY in Cloudflare and run <code>DELETE FROM selfhost WHERE k = 'key_hash'</code> on the D1 database quiet-sync.`)}</p>`);
}

function keyForm(req: Request): string {
  return `<form method="post" action="/link"><input name="key" type="password" autocomplete="off" placeholder="QUIET_KEY" required minlength="${MIN_KEY}" maxlength="200"><button class="btn" type="submit">${tr(req, "得到连接链接", "Get the connection link")}</button></form>`;
}

/** `POST /setup`: a new deployment with no key makes one and shows its link, once; whoever comes first. */
export async function claim(env: Env, base: string, req: Request): Promise<Response> {
  await limitSignIn(env, clientIp(req));
  const t = (z: string, e: string) => tr(req, z, e);
  if ((await keyState(env)).state !== "missing" || !claimOpen(env)) return page(req, t("已经设置过了", "Already set up"), `<h1>${t("已经设置过了", "This server is set up already")}</h1><p>${t("钥匙已经生成过（或者网页设置的时间已过）。在已经连上的设备上点「添加设备」连接别的设备。", "Its key was made already (or the time to set it up here has passed). Choose Add Device on a connected device to connect another.")}</p><p><a href="/">${t("返回", "Back")}</a></p>`, 409);
  const key = newKey(), at = now();
  // Whoever writes it first has it: a second click finds the row there.
  const r = await env.DB.prepare("INSERT OR IGNORE INTO selfhost (k, v) VALUES ('key_hash', ?)").bind(await sha256hex(key)).run();
  if (r.meta.changes !== 1) return page(req, t("已经设置过了", "Already set up"), `<h1>${t("已经设置过了", "This server is set up already")}</h1><p><a href="/">${t("返回", "Back")}</a></p>`, 409);
  await env.DB.batch([
    env.DB.prepare("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_set_at', ?)").bind(String(at)),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'key', 'set up on its page', ?)").bind(OWNER, at),
  ]);
  return linkPage(req, base, key, true);
}

/** `POST /link`: the key typed (QUIET_KEY, set when deploying) checked, its connection link shown. */
export async function linkFor(env: Env, base: string, req: Request): Promise<Response> {
  await limitSignIn(env, clientIp(req));
  const key = String((await req.formData().catch(() => null))?.get("key") ?? "").trim();
  const k = await keyState(env);
  if (!key || key.length > 200 || !k.hash || !same(await sha256hex(key), k.hash)) return page(req, tr(req, "不对", "Not the key"), `<h1>${tr(req, "不是这台服务器的钥匙", "That isn't this server's key")}</h1><p><a href="/">${tr(req, "返回", "Back")}</a></p>`, 401);
  return linkPage(req, base, key, false);
}

/** `/pair#…`: someone opened a pairing link in a browser; the part after # never reaches here. */
export function pairPage(req: Request): Response {
  // The code is after the #, which never reaches the server: the page reads it and makes the button itself, so a
  // phone's camera opening this link lands one tap from Quiet (`appLink`, as the app makes it).
  const script = `var h=location.hash;if(/^#q[kp]_[a-z2-7]+$/.test(h)){var a=document.getElementById("open");a.href="quietmd://open?view=sync&connect="+encodeURIComponent(location.origin+"/pair"+h);a.parentNode.hidden=false;document.getElementById("copy").hidden=true}`;
  return page(req, tr(req, "连接到 Quiet", "Connect to Quiet"), `<h1>${tr(req, "在 Quiet 中打开这个链接", "Open this link in Quiet")}</h1>
<p hidden><a class="btn" id="open" href="#">${tr(req, "在 Quiet 中打开", "Open in Quiet")}</a></p>
<p class="muted">${tr(req, "Quiet 会问「连接到这台服务器？」，点「连接」。还没装 Quiet？到 <a href=\"https://quiet.md\">quiet.md</a> 下载。", "Quiet asks whether to connect to this server: choose Connect. No Quiet yet? Get it at <a href=\"https://quiet.md\">quiet.md</a>.")}</p>
<p id="copy">${tr(req, "这是把设备连接到 Quiet 同步服务器的链接。复制这一页的完整地址（连同 # 后面的部分），粘贴到 Quiet 的「设置 › 同步 › 自己的服务器 › 连接已有的服务器」。", "This is a link to connect a device to a Quiet sync server. Copy this page's address (all of it, with the part after #) and paste it in Quiet: Settings › Sync › Your own server › Connect to a server you have.")}</p>`, 200, script);
}
