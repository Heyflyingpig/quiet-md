import type { Account } from "./account";
import type { Library } from "./library";
import type { Limiter } from "./limiter";

export interface Env {
  DB: D1Database;
  /** Blobs (file contents and chunks), keyed `u/<user id>/o/<sha>`; exports under `exports/<user id>/`. */
  OBJECTS: R2Bucket;
  LIBRARY: DurableObjectNamespace<Library>;
  ACCOUNT: DurableObjectNamespace<Account>;
  /** Sign-in attempts per address (limiter.ts). */
  LIMITER: DurableObjectNamespace<Limiter>;
  /** `dev` | `staging` | `prod`. */
  ENVIRONMENT: string;
  /** Google OAuth client ids accepted as `aud`, comma-separated (desktop, web). */
  GOOGLE_CLIENT_IDS: string;
  /** The desktop client (`Quiet desktop`) and its secret (a wrangler secret), for trading the code the desktop app sends (auth.ts `tradeCode`). Unset: the app trades it itself. */
  GOOGLE_DESKTOP_CLIENT_ID?: string;
  GOOGLE_DESKTOP_CLIENT_SECRET?: string;
  /** Sign in with Apple's client ids accepted as `aud`, comma-separated: the app's bundle id, later a Services ID. Unset: `/v1/auth/apple` is unavailable. */
  APPLE_CLIENT_IDS?: string;
  /** Secrets for trading Apple's authorization code and revoking on deletion (apple.ts): the .p8 key's PEM, its key id, the team id. Without them signing in works and both are skipped. */
  APPLE_P8?: string;
  APPLE_KEY_ID?: string;
  APPLE_TEAM_ID?: string;
  /** Cloudflare Email Service (`send_email` binding), for sign-in codes (email.ts). Without it signing in with email is unavailable. */
  EMAIL?: SendEmail;
  /** The address codes come from (on a domain onboarded to Email Service): `no-reply@quiet.md`. */
  EMAIL_FROM?: string;
  /** The HMAC key codes are kept under (a wrangler secret, at least 16 characters); dev has a fixed one. */
  EMAIL_CODE_SECRET?: string;
  /** `1` only in dev: `id_token` `dev:<email>` signs in without Google. Never set in staging or prod. */
  DEV_AUTH?: string;
  /**
   * Staging only (a wrangler secret): `id_token` `test:<secret>:<email>`
   * signs in without Google, for the automated end-to-end tests. Ignored in prod.
   */
  TEST_AUTH_SECRET?: string;
  /** This Worker's public origin, for links it hands out (an export's download link). */
  PUBLIC_API: string;
  /** app.quiet.md's origin: its `/v1/*` requests, passed on unchanged, carry the web client's session cookie (§12). */
  PUBLIC_WEB?: string;
  /** `open`: anyone with a Google account may make one (dev). Otherwise only the allowlist's (the closed beta, staging and prod). */
  SIGNUP?: string;
  /** End-to-end encrypted libraries (docs/design/cloud-e2ee.md §11): `off` (unset), `opt-in`, `default`. Off: encrypted objects are refused. */
  E2EE?: string;
  /** Apps older than this are asked to update. */
  MIN_APP?: string;
}
