# Quiet cloud sync: the service

The server side of [docs/design/cloud-sync.md](../docs/design/cloud-sync.md): two Cloudflare Workers sharing one D1 database and one R2 bucket. This code lives only on the `feat/cloud-sync` branch until the maintainer approves merging it.

| Directory | What |
|---|---|
| `shared/` | The contract with the app: `protocol.json` (limits, error codes, headers), `objects.ts` (the object format), `api.ts` (request and response bodies), `vectors.json` (objects both sides must encode and hash identically). The Rust side is `crates/core/src/remote/cloud/`; `cargo test remote::cloud` and `npm test` both check against these files. |
| `api/` | Worker `api` (api.quiet.md): routes (`index.ts`), sign-in (`auth.ts`), account-level operations shared with the web Worker (`ops.ts`, exposed to it as the `Internal` entrypoint), the `Account` Durable Object (object index, trees and commits, usage, rate limits, and the account's background jobs) and the `Library` Durable Object (head compare-and-swap, commit log with each commit's size, restore, thinning, live WebSocket). Blobs go to R2 under `u/<user id>/`, exports under `exports/<user id>/`. |
| `api/src/jobs.ts` | The background work, one small step per Durable Object alarm: daily garbage collection with history thinning, exports (a zip written as an R2 multipart upload), removing libraries 30 days after deletion, and deleting accounts. An hourly Cron (`scheduled` → `ops.due`) hands due work to the accounts. |
| `web/` | Worker `web` (app.quiet.md): Google sign-in for the web (authorization code + PKCE + nonce, `__Host-` session cookie), the account page (usage, folders, delete and bring back, export, delete the account), privacy and terms (drafts), status, and `/auth/desktop-done` for the desktop sign-in. No scripts; every change is a same-origin form POST. |
| `migrations/` | D1 schema. |
| `selfhost/` | The same server for someone's own Cloudflare account (`MODE=selfhost`, [docs/design/cloud-self-host.md](../docs/design/cloud-self-host.md)): one user, a server key and one-time pairing codes instead of Google and Apple, files in a Durable Object (`api/src/blobs.ts`) when there is no R2, its own D1 migrations (`api/src/migrations.gen.ts`), no Cron. `selfhost/worker.js` is built by `npm run build:selfhost` and checked by `npm test`; the app embeds it to deploy and upgrade (`crates/core/src/remote/cloud/deploy.rs`). The Deploy to Cloudflare button and its README are there too. `npm run dev:selfhost` runs one locally (`api/wrangler.selfhost.jsonc`). |
| `test/` | vitest inside workerd (`@cloudflare/vitest-pool-workers`): the object format, the API, the lifecycle (restore, undelete, GC, export, account deletion, with tenancy checks), the web pages, Sign in with Apple and email codes. |

## Free Workers plan

The account is on the free plan: no Queues, 50 subrequests and 10 ms of CPU per invocation, five Cron Triggers per account. Long work therefore runs in Durable Object alarms, each step bounded (a few dozen R2/D1/DO calls, at most a 5 MiB read, about a thousand rows) and the next one scheduled immediately; the Cron only finds what is due. Keep new background work in that shape. Things that would need the paid plan (Queues, more Cron Triggers, higher CPU limits) need the maintainer's OK first.

## Working on it

```sh
cd cloud
npm install
npm test               # object format parity, the API, the lifecycle and the web pages, in workerd
npm run typecheck
npm run migrate:dev    # once: the local D1
npm run dev            # api on http://localhost:8787, dev sign-in: id_token "dev:<email>"
```

`DEV_AUTH` is set only in the `dev` environment and is ignored unless `ENVIRONMENT` is `dev`. In staging, `TEST_AUTH_SECRET` (a wrangler secret) enables `id_token` `test:<secret>:<email>` for automated checks, and the web Worker's `POST /auth/test` uses it; `quota-<bytes>@…` emails get that much space.

Deploying staging (approved; never prod without the maintainer):

```sh
npx wrangler d1 migrations apply quiet-accounts-staging -c api/wrangler.jsonc --env staging --remote
npx wrangler deploy -c api/wrangler.jsonc --env staging
../web/build-cloud.sh   # the web client into cloud/web/public: wrangler serves whatever is there, an old build included
npx wrangler deploy -c web/wrangler.jsonc --env staging
```

Signing in with an email code (`api/src/email.ts`, docs/design/cloud-sync.md §4.6) needs, per environment: the `send_email` binding `EMAIL` (in wrangler.jsonc; quiet.md is onboarded with `npx wrangler email sending enable quiet.md`, which made its SPF, DKIM and DMARC records), the var `EMAIL_FROM`, and the HMAC key the codes are kept under: `openssl rand -base64 48 | tr -d '\n' | npx wrangler secret put EMAIL_CODE_SECRET -c api/wrangler.jsonc --env <env>`. Without them `/v1/auth/email/*` answers `unavailable`. Sending to any address needs Workers Paid.

Google sign-in needs, per environment: `GOOGLE_CLIENT_IDS` on the api Worker (the desktop and web client ids, comma-separated), `GOOGLE_WEB_CLIENT_ID` on the web Worker, and the web client's secret through `npx wrangler secret put GOOGLE_WEB_CLIENT_SECRET -c web/wrangler.jsonc --env <env>`. Until then the web sign-in page says sign-in isn't available yet. The desktop app sends the code from Google's page instead of an id token (a proxy may let only the browser reach Google); the api Worker trades it with `GOOGLE_DESKTOP_CLIENT_ID` (a var) and the desktop client's secret: `security find-generic-password -s quiet-google-desktop-secret -a quiet -w | tr -d '\n' | npx wrangler secret put GOOGLE_DESKTOP_CLIENT_SECRET -c api/wrangler.jsonc --env <env>`. Without it the app trades the code itself.

## Closed beta

Until sign-up opens, a new account needs its address (or its `@domain`) on the `allowlist` table (migration `0003`); accounts that already exist sign in as before. Anyone else gets `403 closed_beta` with one sentence that the web page, the app's Settings › Sync and `quiet sync login` all show. Manage the list with:

```sh
cloud/scripts/allowlist.sh staging add someone@gmail.com "beta, Dec"
cloud/scripts/allowlist.sh staging add @example.com "test sign-ins"   # staging: every test account
cloud/scripts/allowlist.sh staging list
cloud/scripts/allowlist.sh prod remove someone@gmail.com
```

The check is skipped only where the var `SIGNUP` is `open` (the `dev` environment); to open sign-up later, set it for that environment instead of emptying the list.

## Abuse limits at the edge

Sign-ins are limited in the Worker to `auth_per_ip_per_minute` per address (`api/src/limiter.ts`: one small Durable Object per address hash, forgotten two minutes after the last attempt; the web Worker passes the browser's `CF-Connecting-IP` to `Internal.signIn`). Before opening a domain, also add a WAF rate-limiting rule in the dashboard (Security › WAF › Rate limiting rules; the free plan has one), which turns floods away before they cost a Worker invocation:

- **If** `(http.host in {"api.quiet.md" "app.quiet.md"} and (starts_with(http.request.uri.path, "/v1/auth/") or starts_with(http.request.uri.path, "/auth/")))`
- **Count by** IP, **when** more than **30 requests in 1 minute** (above the Worker's 20, so the Worker's own answer and Retry-After are what people normally see)
- **Then** Block for 1 minute (the free plan's only duration is 10 s; use it there)

The same for staging with its two hosts. Keep the paths in step with the routes in `api/src/index.ts` and `web/src/index.ts`.

## Rules

- Change the object format or the API on both sides together: `shared/` and `crates/core/src/remote/cloud/{object,api}.rs`, plus `vectors.json` when an encoding changes.
- Every lookup goes through the session's user id. A library id, an object id or an export id alone never grants access; the web Worker passes only the user id of its own cookie session to `Internal`.
- Background work is idempotent per step: a step may run again after a crash and must produce the same result.
