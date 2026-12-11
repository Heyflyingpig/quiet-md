// The service's HTTP API (docs/design/cloud-sync.md §3): limits, bodies and
// errors, the same as crates/core/src/remote/cloud/api.rs (both checked
// against protocol.json).

import protocol from "./protocol.json";
import type { Kind } from "./objects";

export const P = protocol;
export type ErrorCode = keyof typeof protocol.errors;
export const H = protocol.headers;

/** `head`: on `head_moved`, where the head is now (so the device needn't ask). */
export interface ErrorBody { error: { code: ErrorCode; message: string; retry_after?: number; missing?: string[]; head?: Head } }

/**
 * `POST /v1/auth/google`: Google's id token, or (no id_token) the code the desktop app's loopback port got
 * from Google's page, for the service to trade with the desktop client's secret (`bad_request` `code` when
 * it can't: the app trades it itself; an older service says `bad_request` `id_token`).
 */
export interface GoogleSignIn extends Partial<GoogleCode> { id_token?: string; device_id: string; device_name: string; platform: string }
/** Google's code with its PKCE verifier, the loopback redirect it went to (`http://127.0.0.1:<port>`) and the nonce its id token carries. */
export interface GoogleCode { code: string; code_verifier: string; redirect_uri: string; nonce: string }
/** `POST /v1/auth/apple` (the iPhone and iPad app): Apple's identity token, its authorization code, the nonce in the clear (the token carries its SHA-256), and the name Apple gives only the first time. */
export interface AppleSignIn { identity_token: string; authorization_code?: string; nonce: string; name?: string; device_id: string; device_name: string; platform: string }
/**
 * `POST /v1/auth/email/start`: send a sign-in code to `email`. The answer is the same whether or not an
 * account has that address (`EmailSent`); `rate_limited` with `retry_after` before `resend_after` has passed.
 * `POST /v1/auth/email/verify` (`EmailSignIn`): the code for a session, as the other sign-ins.
 */
export interface EmailStart { email: string }
export interface EmailSent { sent: true; resend_after: number; expires_in: number }
export interface EmailSignIn { email: string; code: string; device_id: string; device_name: string; platform: string }
/** Why a code was refused (`unauthorized`'s message), which the clients tell apart: try again, or ask for a new one. */
export const EMAIL_CODE_WRONG = "that code isn't right";
export const EMAIL_CODE_EXPIRED = "that code has expired or was used; ask for a new one";
export interface User { id: string; email: string; name: string; picture: string | null; plan: string }
export interface SignedIn { token: string; user: User }
/** `pending`: of `history`, what no version reaches yet (the encrypted copy of a folder being encrypted, an upload cut short):
 * it becomes current once committed, or is swept within a week. Absent from a service before it. */
export interface Usage { current: number; history: number; quota: number; pending?: number }
export interface Limits { max_file_bytes: number; max_files_per_library: number; upload_bytes_per_hour: number }
export interface Me { user: User; usage: Usage; limits: Limits; sign_ins: SignInMethod[] }
/** Bytes and files. */
export interface Amount { bytes: number; files: number }
/**
 * `GET /v1/me/space` (Settings › Sync's 管理空间): where the account's space goes, by folder.
 * A folder's current files by kind (`documents`; `attachments`, what an asset folder holds;
 * `trash`, Quiet's 回收站 in `.quiet/trash/`; `other`, the rest of `.quiet/`), its largest,
 * and what only older versions hold (each kept version counted once), the largest first. From
 * the history index, so a file in two folders counts in both; `usage` is the account's own count.
 */
export interface Space { usage: Usage; libraries: LibrarySpace[]; deleted: LibrarySpace[] }
export interface LibrarySpace {
  id: string; name: string; deleted: number | null;
  current: Amount; kinds: { documents: Amount; attachments: Amount; trash: Amount; other: Amount };
  history: Amount; largest: { path: string; size: number }[];
  largest_history: { path: string; bytes: number; versions: number; deleted: boolean }[];
  /** Current files as people sort them (docs/design/cloud-space.md §2); `internal`: `.quiet/` but its 回收站. */
  types: SpaceTypes;
  /** What only the history of files no longer there holds. */
  history_deleted: Amount;
  /** What only the history of `.quiet/`'s own files holds (索引和设置, shown as one). */
  history_internal: Amount;
  /** About what clearing the history older than 7, 30 and 90 days frees (bytes). */
  history_age: { d7: number; d30: number; d90: number };
  /** Current files whose contents another current file has too: groups, files, and the bytes of the copies past the first (the cloud keeps one). */
  duplicates: { groups: number; files: number; bytes: number };
}
export interface SpaceTypes { documents: Amount; pictures: Amount; files: Amount; tables: Amount; internal: Amount; trash: Amount }
/** What `GET /v1/libraries/:id/space/files` lists: a folder's current files, what its history holds by file, or its duplicates. */
export type SpaceView = "files" | "history" | "duplicates";
export type SpaceType = "all" | "documents" | "pictures" | "files" | "tables";
export type SpaceSort = "size" | "name" | "time" | "versions";
/**
 * One row: `size` its current size (history: the latest version's), `time` when it last changed, `versions` the older versions
 * kept, `history_bytes` what only they hold, `deleted` no longer there, `copies` how many current files have its contents, `group` (duplicates) their sha.
 */
export interface SpaceFile { path: string; size: number; sha: string | null; time: number; versions: number; history_bytes: number; deleted: boolean; copies: number; group: string | null }
export interface SpaceFiles { total: number; items: SpaceFile[] }
/**
 * `POST /v1/libraries/:id/history/clear`'s body: nothing clears all of it; `before` (ms) the history older than that;
 * `paths` those files' older versions; `deleted` every file no longer there; `internal` `.quiet/`'s own (索引和设置).
 */
export interface ClearHistory { before?: number; paths?: string[]; deleted?: boolean; internal?: boolean }
/** One way to sign in to the account (`Me.sign_ins`): the provider and the address it gave (Apple's may be its relay). */
/** Why adding a way to sign in was refused (`forbidden`'s message), which the clients tell apart. */
export const LINK_IN_USE = "it signs in to another Quiet account that has folders";
export const LINK_HAS_ONE = "this account already signs in with another account of that kind";
export interface SignInMethod { provider: "google" | "apple" | "email"; email: string }
/**
 * `POST /v1/me/sign-ins`: one more way to sign in to this account, proved as signing in proves it (Google's id token,
 * Apple's token with its nonce and code, or an email address with the code sent to it). An identity already on an account with nothing in it moves here (that
 * account goes); on one with folders it is refused. `DELETE /v1/me/sign-ins/:provider` takes one away, never the last.
 * Both answer with the account's sign-ins as they are then.
 */
export type LinkSignIn = ({ provider: "google"; id_token?: string; nonce?: string } & Partial<Omit<GoogleCode, "nonce">>) | { provider: "email"; email: string; code: string } | ({ provider: "apple" } & Omit<AppleSignIn, "device_id" | "device_name" | "platform">);
/**
 * `GET /v1/sessions`: the account's sign-ins that still work, most recently used first. `id` is the
 * first 16 hex digits of the token's hash (the token itself is never kept); `current`: the one asking.
 * `DELETE /v1/sessions/:id` ends one, `DELETE /v1/sessions` all of them (this one too).
 */
export interface Session { id: string; kind: "app" | "cli" | "web"; device_name: string; platform: string; app_version: string; created: number; last_seen: number; current: boolean }
export interface Sessions { sessions: Session[] }
/** What ending sessions did: how many ended, and whether the asking one was among them. */
export interface Revoked { revoked: number; current: boolean }
export interface Library {
  id: string; name: string; format: number; head: string | null; created: number; updated: number; bytes: number; files: number;
  /** `none`, or `x1`: end-to-end encrypted (docs/design/cloud-e2ee.md); then `name` is empty and `meta` holds it, sealed. */
  enc?: string; meta?: string | null;
  /** An encrypted library made from a plaintext one: when the service let go of the plaintext (§8). */
  plaintext_purged?: number | null;
}
/** `GET /v1/libraries?deleted=1`: libraries deleted in the last 30 days, which can still be brought back. */
export interface DeletedLibrary extends Library { deleted: number; purge_at: number }
export interface DeletedLibraries { libraries: DeletedLibrary[] }
export interface NewLibrary { name: string; format: number; enc?: string; meta?: string; keys?: LibraryKey[] }

// ---- End-to-end encryption (docs/design/cloud-e2ee.md §6, §7): what the devices keep here, sealed or signed ----

/** One record of the account's device list, as the device wrote it. */
export interface KeyRecord { seq: number; body: string }
/** `GET /v1/keys/log?after=n`. */
export interface KeyLog { records: KeyRecord[] }
/** `POST /v1/keys/log`: appended only right after the last (`seq` = last + 1), else 409 `head_moved`. */
export type AppendKey = KeyRecord;
/** The account root key sealed to one recipient (its key fingerprint), per epoch. */
export interface KeyBox { epoch: number; recipient: string; box: string }
/** `GET /v1/keys/boxes`; `PUT` stores `boxes` and removes `remove`. */
export interface KeyBoxes { boxes: KeyBox[] }
export interface PutKeyBoxes { boxes: KeyBox[]; remove?: { epoch: number; recipient: string }[] }
/** A library's key per epoch, wrapped under the root key. `GET / PUT /v1/libraries/:id/keys`. */
export interface LibraryKey { epoch: number; box: string }
export interface LibraryKeys { keys: LibraryKey[] }
/** `POST /v1/keys/pair`: a mailbox two devices pair through (§6.3), for ten minutes. */
export interface PairBox { id: string; expires: number }
/** `GET /v1/keys/pair`: the account's pairings still open, newest first. */
export interface PairBoxes { pairings: PairBox[] }
/** `PUT /v1/keys/pair/:id`: one message; `GET /v1/keys/pair/:id?after=n`: those after the nth. */
export interface PairMessage { n: number; body: string }
export interface PairMessages { messages: PairMessage[] }
/** `POST /v1/libraries/:id/encrypt`: a plaintext library's head swapped for its encrypted copy (§8). */
/** `POST /v1/libraries/:id/encrypt`: the history copied encrypted (`commits`, oldest first, each with its original's `times`), the head swapped in one step. */
export interface EncryptLibrary { expect: string | null; commits?: string[]; commit?: string; times?: number[]; meta: string; keys: LibraryKey[] }
export interface RenameLibrary { name?: string; meta?: string }
export interface Libraries { libraries: Library[] }
export interface Head { commit: string | null; seq: number }
export interface MoveHead { expect: string | null; commit: string }
/**
 * `POST /v1/libraries/:id/commit`: a push in one request. The body is this
 * as one line of JSON, `\n`, then the objects in the batch framing (at most
 * `max_upload_objects`, `max_request_bytes` in all); they are stored, the
 * commit checked and the head moved from `expect` as `POST .../head` does,
 * with the same answers ([`Head`], or 409 `head_moved` / `missing_objects`).
 */
export interface Push { expect: string | null; commit: string }
/** `POST /v1/libraries/:id/changes`: what changed from commit `from` (null: nothing) to `to` (absent: the head). `budget`: bytes of contents to send along, at most `max_inline_bytes`. */
export interface ChangesFrom { from: string | null; to?: string | null; budget?: number }
/** A file that differs: `before` and `sha` its blob ids on each side (null: not there); `size` and `chunks` the new side's. */
export interface ChangedFile { path: string; before: string | null; sha: string | null; size: number; chunks?: string }
/**
 * The answer to `/changes`: one line of this JSON, `\n`, then in the batch
 * framing `to`'s commit and the trees it adds (so the device can build on it
 * without fetching them), and the contents of changed files, smallest
 * first, as many as fit the budget (the rest are fetched as usual). `changes` null: the service won't
 * work it out (`from` isn't stored, or the difference is too big); compare
 * the trees on the device.
 */
export interface Changes { head: Head; to: string | null; changes: ChangedFile[] | null }
export interface LogEntry { seq: number; commit: string; parent: string | null; time: number; device_name: string; message: string }
export interface Log { commits: LogEntry[] }
export interface FileVersion { commit: string; sha: string | null; size: number; time: number; device_name: string }
export interface History { versions: FileVersion[] }
export interface Restore { commit: string }
/** `DELETE /v1/me`: the account's email, typed by the person, as a guard against accidents. */
export interface DeleteAccount { confirm: string }
/** `POST /v1/libraries/:id/history`: one file's versions (the path never goes in the address). */
export interface HistoryOf { path: string }

/** `POST /v1/me/export`; `tz_offset`: the client's minutes east of UTC, for the zip's file times (else where the request came from). */
export interface NewExport { history?: boolean; tz_offset?: number }
/** `POST /v1/me/export`, `GET /v1/me/export[/:id]`; `url` is a one-time download link, only while `ready`. */
export interface Export {
  id: string;
  status: "running" | "ready" | "downloaded" | "expired" | "failed";
  history: boolean;
  created: number;
  ready: number | null;
  expires: number | null;
  bytes: number;
  files: number;
  url: string | null;
}
export interface Exports { exports: Export[] }
export interface Shas { shas: string[] }
export interface Missing { missing: string[] }
/** `mode` and `server` only on a self-hosted server (docs/design/cloud-self-host.md). */
export interface Status { ok: boolean; protocol: number; min_protocol: number; min_app: string | null; message: string | null; mode?: "selfhost"; server?: ServerInfo; /** End-to-end encryption here (cloud-e2ee.md §11): "default" makes new folders encrypted and moves the old ones over. */ e2ee: "off" | "opt-in" | "default" }
/**
 * A self-hosted server: the code's version, where files are kept (`do`: Durable Objects, `r2`), the region its
 * data was placed in, whether a usable key is set (`weak`: QUIET_KEY under 16 characters), the space allowed.
 */
export interface ServerInfo { version: string; storage: "do" | "r2"; region: string; key: "set" | "weak" | "missing"; quota: number }
/** `POST /v1/auth/pair` (self-hosted): the server key or a one-time pairing code (`qp_…`), for a session like a sign-in's. */
export interface PairSignIn { secret: string; device_id: string; device_name: string; platform: string }
/** `POST /v1/pair`: a pairing code for another device, the link that carries it, when it stops working. */
export interface PairCode { code: string; link: string; expires: number }
/** `POST /v1/selfhost/key`: the server's new key (shown once) and the link that carries it. */
export interface NewKey { key: string; link: string }
export type Live = { type: "head"; commit: string | null; seq: number } | { type: "ping" } | { type: "pong" } | { type: "peers"; devices: number };
/**
 * A device that opens the live feed with `?caps=changes` gets another device's
 * head move as a binary message instead: `/changes`' answer from the head's
 * parent `from` to it (`head`, `to`, `changes`, then the commit, its new trees
 * and small contents in the batch framing), so its pull needs no request. Past
 * about 1 MB, or when working it out fails, the plain `head` comes.
 */
export interface Fed extends Changes { from: string | null }
export const CAPS_CHANGES = "changes";
/**
 * With `?caps=peers` (beside `changes`: `?caps=changes,peers`) the feed also
 * says how many other devices have the library's feed open, when it is opened
 * and whenever one comes or goes: `{ type: "peers", devices }`. A device saves
 * and pushes sooner while another is there to see it.
 */
export const CAPS_PEERS = "peers";

/** A line of JSON, then objects in the batch framing: `/commit`'s body and `/changes`' answer. */
export function encodeFramed(head: unknown, objects: [string, Kind, Uint8Array][]): Uint8Array {
  const h = new TextEncoder().encode(JSON.stringify(head) + "\n"), b = encodeBatch(objects);
  const out = new Uint8Array(h.length + b.length);
  out.set(h); out.set(b, h.length);
  return out;
}

export function decodeFramed<T>(b: Uint8Array): [T, [string, Kind, Uint8Array][]] {
  const nl = b.indexOf(10);
  if (nl < 0) throw new Error("bad framing");
  let head: T;
  try { head = JSON.parse(new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(b.subarray(0, nl))); } catch { throw new Error("bad framing"); }
  return [head, decodeBatch(b.subarray(nl + 1))];
}

/** `/objects/batch`: each object as `<sha> <kind> <length>\n` and its bytes. */
export function encodeBatch(objects: [string, Kind, Uint8Array][]): Uint8Array {
  const enc = new TextEncoder();
  const parts = objects.flatMap(([sha, kind, b]) => [enc.encode(`${sha} ${kind} ${b.length}\n`), b]);
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}

export function decodeBatch(b: Uint8Array): [string, Kind, Uint8Array][] {
  const dec = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });
  const out: [string, Kind, Uint8Array][] = [];
  let at = 0;
  while (at < b.length) {
    const nl = b.indexOf(10, at);
    if (nl < 0) throw new Error("bad framing");
    const [sha, kind, len, extra] = dec.decode(b.subarray(at, nl)).split(" ");
    const n = Number(len);
    if (extra !== undefined || !["blob", "tree", "commit", "chunks"].includes(kind) || !Number.isSafeInteger(n) || n < 0 || nl + 1 + n > b.length) throw new Error("bad framing");
    out.push([sha, kind as Kind, b.subarray(nl + 1, nl + 1 + n)]);
    at = nl + 1 + n;
  }
  return out;
}
