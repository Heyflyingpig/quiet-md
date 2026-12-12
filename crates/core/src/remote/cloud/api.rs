//! The service's HTTP API (cloud-sync.md §3): its limits, its request and
//! response bodies and its errors, mirrored in `cloud/shared/`. The numbers
//! are checked against `cloud/shared/protocol.json` by a test, so the two
//! sides can't drift.

use super::super::{Error, Sha};
use serde::{Deserialize, Serialize};

/// `Quiet-Protocol` sent with every request.
pub const PROTOCOL: u32 = 3;
/// The folder format a commit may carry (`store::FORMAT`).
pub const FORMAT: u32 = 6;
/// The largest request or response body for one object.
pub const MAX_REQUEST_BYTES: u64 = 32 * 1024 * 1024;
/// The largest file (also bounded by the account's space).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
/// The space of a beta account, history included.
pub const QUOTA_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_FILES_PER_LIBRARY: u64 = 500_000;
/// Ids in one `/objects/missing` or `/objects/batch`.
pub const MAX_SHAS_PER_REQUEST: usize = 1000;
/// Bytes one `/objects/batch` response carries at most (objects past it are left for the next).
pub const MAX_BATCH_BYTES: u64 = 16 * 1024 * 1024;
/// Objects one `/objects/upload` carries at most (and at most [`MAX_REQUEST_BYTES`] in all).
pub const MAX_UPLOAD_OBJECTS: usize = 40;
/// Contents one `/changes` answer carries at most (and its default `budget`).
pub const MAX_INLINE_BYTES: u64 = 8 * 1024 * 1024;
pub const REQUESTS_PER_MINUTE: u32 = 600;
pub const UPLOAD_BYTES_PER_HOUR: u64 = 2 * 1024 * 1024 * 1024;
/// Commits to one library per [`COMMIT_WINDOW_SECONDS`].
pub const COMMITS_PER_WINDOW: u32 = 20;
pub const COMMIT_WINDOW_SECONDS: u32 = 10;
pub const AUTH_PER_IP_PER_MINUTE: u32 = 20;

/// The headers every request carries.
pub const H_PROTOCOL: &str = "Quiet-Protocol";
/// `<version>/<platform>`, e.g. `0.2.1/macos`.
pub const H_APP: &str = "Quiet-App";
/// An object's kind on `PUT /objects/:sha` and in its `GET` response.
pub const H_OBJECT: &str = "Quiet-Object";

/// Error codes in `{error: {code}}`, with the status each comes with.
pub const ERRORS: &[(&str, u16)] = &[
    ("bad_request", 400),
    ("bad_object", 400),
    ("unauthorized", 401),
    ("forbidden", 403),
    ("closed_beta", 403),
    ("not_found", 404),
    ("head_moved", 409),
    ("missing_objects", 409),
    ("gone", 410),
    ("too_large", 413),
    ("quota_exceeded", 413),
    ("upgrade_required", 426),
    ("rate_limited", 429),
    ("internal", 500),
    ("unavailable", 503),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody { pub error: ErrorInfo }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    /// Seconds to wait before trying again (429, 503).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u64>,
    /// `missing_objects`: which ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<Vec<Sha>>,
    /// `head_moved`: where the head is now (older services leave it out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<Head>,
}

impl ErrorBody {
    pub fn new(code: &str, message: impl Into<String>) -> Self { ErrorBody { error: ErrorInfo { code: code.into(), message: message.into(), retry_after: None, missing: None, head: None } } }
    pub fn status(&self) -> u16 { ERRORS.iter().find(|(c, _)| *c == self.error.code).map_or(500, |(_, s)| *s) }
}

/// `closed_beta`'s message: a new account whose address isn't on the beta's list. Every client shows this sentence.
pub const CLOSED_BETA: &str = "Quiet sync is in a closed beta, and this Google account isn't on the list yet.";

/// What a failed response means for sync; `now` is Unix seconds.
pub fn error_from(status: u16, body: &[u8], now: u64) -> Error {
    let b: Option<ErrorBody> = serde_json::from_slice(body).ok();
    let msg = b.as_ref().map_or_else(|| format!("HTTP {status}"), |b| b.error.message.clone());
    let code = b.as_ref().map(|b| b.error.code.as_str()).unwrap_or("");
    let retry = b.as_ref().and_then(|b| b.error.retry_after);
    match (code, status) {
        ("closed_beta", _) => Error::Auth(CLOSED_BETA.into()),
        ("unauthorized" | "forbidden", _) => Error::Auth(msg),
        // A refusal not in the service's words (a proxy's, a VPN's, Cloudflare's own page in front of a
        // server of one's own) says nothing about the sign-in: tried again like the network, never taken
        // for a session that ran out, which a server of one's own showed as its connection lost.
        (_, 401 | 403) if b.is_none() => Error::Offline(format!("HTTP {status}, not from the sync service (a proxy, VPN or firewall in between?)")),
        (_, 401 | 403) => Error::Auth(msg),
        ("not_found" | "gone", _) | (_, 404 | 410) => Error::NotFound(msg),
        ("head_moved", _) => Error::Rejected,
        ("too_large" | "quota_exceeded", _) | (_, 413) => Error::Quota(msg),
        ("upgrade_required", _) | (_, 426) => Error::Upgrade,
        ("rate_limited", _) | (_, 429) => Error::RateLimited { reset: retry.map(|r| now + r) },
        // the service's own trouble passes, as the network's does: tried again, never put to the person
        (_, 500..=599) => Error::Offline(msg),
        _ => Error::Other(msg),
    }
}

// ------------------------------------------------------------ bodies

/// `POST /v1/auth/google`: Google's id token, or (empty) the code from Google's page for the
/// service to trade with the desktop client's secret, so the app needn't reach Google itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleSignIn {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id_token: String,
    #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
    pub code: Option<GoogleCode>,
    /// The app's device id (FORMAT 6) and its name.
    pub device_id: String,
    pub device_name: String,
    /// `macos`, `windows`, `linux`, `ios`, `web`, `cli`.
    pub platform: String,
}

/// What Google's page sent back to the desktop app's loopback port, with what the service needs
/// to trade it: the PKCE verifier, the redirect it was sent to (`http://127.0.0.1:<port>`) and the
/// nonce its id token must carry. An older service answers `bad_request` (`id_token`), one without
/// the client's secret `bad_request` (`code`): the app trades it itself then.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleCode { pub code: String, pub code_verifier: String, pub redirect_uri: String, pub nonce: String }

/// `POST /v1/auth/apple`: Sign in with Apple's answer. `nonce` is the raw one; Apple's token
/// carries its SHA-256. `name` comes only the first time a person authorizes the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppleSignIn {
    pub identity_token: String,
    pub authorization_code: String,
    pub nonce: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
}

/// `POST /v1/auth/email/start`: a sign-in code to `email`. The answer is the same whether or not an account has the address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailStart { pub email: String }

/// What `/v1/auth/email/start` answers: seconds until another code may be asked for, and until this one expires.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailSent { pub resend_after: u64, pub expires_in: u64 }

/// `POST /v1/auth/email/verify`: the code sent to `email`, for a session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailSignIn { pub email: String, pub code: String, pub device_id: String, pub device_name: String, pub platform: String }

/// Why a code was refused (`unauthorized`'s message; cloud/shared/api.ts): try again, or ask for a new one.
pub const EMAIL_CODE_WRONG: &str = "that code isn't right";
pub const EMAIL_CODE_EXPIRED: &str = "that code has expired or was used; ask for a new one";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedIn { pub token: String, pub user: User }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    pub name: String,
    #[serde(default)]
    pub picture: Option<String>,
    pub plan: String,
}

/// `GET /v1/me`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me { pub user: User, pub usage: Usage, pub limits: Limits, #[serde(default)] pub sign_ins: Vec<SignInMethod> }

/// One of the ways to sign in to the account (`google`, `apple` or `email`, with that account's email), Google first.
/// `POST /v1/me/sign-ins` adds one ([`LinkSignIn`]), `DELETE /v1/me/sign-ins/:provider` takes one away (never the last).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInMethod { pub provider: String, pub email: String }

/// `POST /v1/me/sign-ins`: Google's id token, Sign in with Apple's answer (as [`AppleSignIn`], without the device), or an address and the code sent to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum LinkSignIn {
    Google {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        id_token: String,
        #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
        code: Option<GoogleCode>,
    },
    Apple { identity_token: String, #[serde(skip_serializing_if = "String::is_empty")] authorization_code: String, nonce: String, #[serde(skip_serializing_if = "Option::is_none")] name: Option<String> },
    Email { email: String, code: String },
}

/// Why adding a way to sign in was refused (`forbidden`'s message; cloud/shared/api.ts).
pub const LINK_IN_USE: &str = "it signs in to another Quiet account that has folders";
pub const LINK_HAS_ONE: &str = "this account already signs in with another account of that kind";

#[derive(Deserialize)]
pub struct SignIns { pub sign_ins: Vec<SignInMethod> }

/// `GET /v1/sessions`: one of the account's sign-ins that still work. `id` is the start of the
/// token's hash; `current`, the session asking. `DELETE /v1/sessions/:id` ends one, `DELETE /v1/sessions` all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    /// `app`, `cli` or `web`.
    pub kind: String,
    pub device_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub app_version: String,
    pub created: u64,
    pub last_seen: u64,
    #[serde(default)]
    pub current: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sessions { pub sessions: Vec<Session> }
/// What ending sessions did: how many, and whether the asking one was among them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revoked { pub revoked: u32, pub current: bool }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Bytes of the libraries' current files.
    pub current: u64,
    /// Bytes only older versions hold, and (`pending`) what no version holds yet.
    pub history: u64,
    pub quota: u64,
    /// Of `history`, what no version reaches yet: the encrypted copy of a folder being encrypted (its plaintext
    /// goes once it is done), an upload cut short. Current once committed, else swept within a week. 0 from a
    /// service before it.
    #[serde(default)]
    pub pending: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_files_per_library: u64,
    pub upload_bytes_per_hour: u64,
}

/// A library: one top-level folder in the cloud.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub format: u32,
    pub head: Option<Sha>,
    /// Milliseconds since 1970.
    pub created: u64,
    pub updated: u64,
    pub bytes: u64,
    pub files: u64,
    /// `x1`: end-to-end encrypted (cloud-e2ee.md); then `name` is empty and `meta` holds it, sealed. Absent: `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    /// An encrypted library made from a plaintext one: when the service let go of the plaintext (§8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plaintext_purged: Option<u64>,
}

impl Library {
    pub fn encrypted(&self) -> bool { self.enc.as_deref() == Some(ENC_E2EE) }
}

/// An end-to-end encrypted library's `enc`.
pub const ENC_E2EE: &str = "x1";

/// `POST /v1/libraries`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewLibrary {
    pub name: String,
    pub format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<LibraryKey>,
}

// ---- End-to-end encryption's keys (cloud-e2ee.md §6, §7; cloud/shared/api.ts) ----

/// One record of the account's device list, as the device wrote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRecord { pub seq: u64, pub body: String }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyLog { pub records: Vec<KeyRecord> }
/// The account root key sealed to one recipient (its key fingerprint), per epoch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBox { pub epoch: u32, pub recipient: String, #[serde(rename = "box")] pub sealed: String }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBoxes { pub boxes: Vec<KeyBox> }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxAt { pub epoch: u32, pub recipient: String }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutKeyBoxes { pub boxes: Vec<KeyBox>, #[serde(default, skip_serializing_if = "Vec::is_empty")] pub remove: Vec<BoxAt> }
/// A library's key per epoch, wrapped under the root key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryKey { pub epoch: u32, #[serde(rename = "box")] pub sealed: String }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryKeys { pub keys: Vec<LibraryKey> }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairBox { pub id: String, pub expires: u64 }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairBoxes { pub pairings: Vec<PairBox> }
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairMessage { pub n: u64, pub body: String }
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairMessages { pub messages: Vec<PairMessage> }
/// `POST /v1/libraries/:id/encrypt`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptLibrary {
    pub expect: Option<Sha>,
    pub commits: Vec<Sha>,
    /// When each original came in (ms), for the copies: thinning treats the history as it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<u64>,
    pub meta: String,
    pub keys: Vec<LibraryKey>,
}

/// `PATCH /v1/libraries/:id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameLibrary {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Libraries { pub libraries: Vec<Library> }

/// A library removed from the cloud, restorable until `purge_at` (`GET /v1/libraries?deleted=1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedLibrary {
    #[serde(flatten)]
    pub library: Library,
    pub deleted: u64,
    pub purge_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletedLibraries { pub libraries: Vec<DeletedLibrary> }

/// Bytes and files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Amount { pub bytes: u64, pub files: u64 }

/// `GET /v1/me/space` (Settings › Sync's 管理空间): where the account's space goes, by folder;
/// `POST /v1/libraries/:id/history/clear` and `POST /v1/libraries/:id/purge` answer with it too.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space { pub usage: Usage, pub libraries: Vec<LibrarySpace>, #[serde(default)] pub deleted: Vec<LibrarySpace> }

/// A folder's current files by kind, its largest, and what only older versions hold (largest first).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySpace {
    pub id: String,
    pub name: String,
    /// When it was removed from the cloud (milliseconds since 1970); None: it's there.
    #[serde(default)]
    pub deleted: Option<u64>,
    pub current: Amount,
    pub kinds: Kinds,
    pub history: Amount,
    #[serde(default)]
    pub largest: Vec<Sized>,
    #[serde(default)]
    pub largest_history: Vec<Kept>,
    /// Current files as people sort them (docs/design/cloud-space.md); a service before 2026-12-09 leaves them out.
    #[serde(default)]
    pub types: Types,
    /// What only the history of files no longer there holds.
    #[serde(default)]
    pub history_deleted: Amount,
    /// What only the history of `.quiet/`'s own files holds (索引和设置).
    #[serde(default)]
    pub history_internal: Amount,
    /// About what clearing the history older than 7, 30, 90 days frees.
    #[serde(default)]
    pub history_age: Ages,
    /// Current files sharing contents: groups, files, and the bytes of the copies past the first (the cloud keeps one).
    #[serde(default)]
    pub duplicates: Duplicates,
}

/// Current files by type: documents (boards too), pictures, other attachments, 数据表, `.quiet/`'s own, the 回收站.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Types {
    /// Whether the service sent them (2026-12-09 on): an older one leaves `types` out, and with it the lists,
    /// the duplicates and clearing by time or file (`unsupported`); the page keeps to what it had then.
    #[serde(default = "sent")] pub known: bool,
    #[serde(default)] pub documents: Amount, #[serde(default)] pub pictures: Amount, #[serde(default)] pub files: Amount,
    #[serde(default)] pub tables: Amount, #[serde(default)] pub internal: Amount, #[serde(default)] pub trash: Amount,
}

fn sent() -> bool { true }

/// A route the service doesn't have yet (one before 2026-12-09, a self-hosted one not updated, an app ahead of
/// its service): what asked it isn't offered, not said as an error.
pub fn unsupported(e: &Error) -> bool { matches!(e, Error::NotFound(m) if m.starts_with("no route")) }

/// Bytes freed by clearing the history older than 7, 30 and 90 days.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ages { #[serde(default)] pub d7: u64, #[serde(default)] pub d30: u64, #[serde(default)] pub d90: u64 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Duplicates { #[serde(default)] pub groups: u64, #[serde(default)] pub files: u64, #[serde(default)] pub bytes: u64 }

/// What `GET /v1/libraries/:id/space/files` lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceList { #[default] Files, History, Duplicates }
/// The type a list keeps to (None: all).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceType { Documents, Pictures, Files, Tables }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceSort { #[default] Size, Name, Time, Versions }

impl SpaceList { pub fn key(self) -> &'static str { match self { Self::Files => "files", Self::History => "history", Self::Duplicates => "duplicates" } } }
impl SpaceType { pub fn key(self) -> &'static str { match self { Self::Documents => "documents", Self::Pictures => "pictures", Self::Files => "files", Self::Tables => "tables" } } }
impl SpaceSort { pub fn key(self) -> &'static str { match self { Self::Size => "size", Self::Name => "name", Self::Time => "time", Self::Versions => "versions" } } }

/// A row of a folder's list: its current size (history: the latest version's), when it last changed, the older
/// versions kept and what only they hold, whether it is gone, how many current files share its contents, and
/// (duplicates) the group it is in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceFile {
    pub path: String,
    #[serde(default)] pub size: u64,
    #[serde(default)] pub sha: Option<String>,
    #[serde(default)] pub time: u64,
    #[serde(default)] pub versions: u64,
    #[serde(default)] pub history_bytes: u64,
    #[serde(default)] pub deleted: bool,
    #[serde(default)] pub copies: u64,
    #[serde(default)] pub group: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceFiles { pub total: u64, pub items: Vec<SpaceFile> }

/// `POST /v1/libraries/:id/history/clear`: nothing clears all of it; `before` (ms) the history older than that;
/// `paths` those files' older versions, `deleted` every file no longer there, `internal` `.quiet/`'s own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClearHistory {
    #[serde(default, skip_serializing_if = "Option::is_none")] pub before: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub deleted: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub internal: bool,
}

impl ClearHistory {
    /// Everything (an empty body), as older services understand it too.
    pub fn all(&self) -> bool { self.before.is_none() && self.paths.is_empty() && !self.deleted && !self.internal }
}

/// Current files by kind: documents, what asset folders hold, Quiet's 回收站 (`.quiet/trash/`), the rest of `.quiet/`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kinds { pub documents: Amount, pub attachments: Amount, pub trash: Amount, pub other: Amount }

/// A current file and its size.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sized { pub path: String, pub size: u64 }

/// A file's older versions: what they hold, how many, and whether the file itself is gone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept { pub path: String, pub bytes: u64, pub versions: u64, pub deleted: bool }

/// `POST /v1/me/export`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewExport { pub history: bool }

/// An export of the whole account (`POST /v1/me/export`, `GET /v1/me/export[/:id]`); `url` is a one-time
/// download link, only while `ready`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    pub id: String,
    /// running, ready, downloaded, expired, failed.
    pub status: String,
    pub history: bool,
    pub created: u64,
    pub ready: Option<u64>,
    pub expires: Option<u64>,
    pub bytes: u64,
    pub files: u64,
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exports { pub exports: Vec<Export> }

/// `DELETE /v1/me`: the account's email, as a guard against accidents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteAccount { pub confirm: String }

/// `GET /v1/libraries/:id/head`; also the body of a 409 and of the live feed's `head`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head { pub commit: Option<Sha>, pub seq: u64 }

/// `POST /v1/libraries/:id/head`: move from `expect` to `commit`, or 409 with the head.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveHead { pub expect: Option<Sha>, pub commit: Sha }

/// `POST /v1/libraries/:id/commit`: a push in one request. The body is this
/// as one line of JSON, then the objects in the batch framing
/// ([`encode_framed`]; at most [`MAX_UPLOAD_OBJECTS`] and
/// [`MAX_REQUEST_BYTES`]); the answers are `POST .../head`'s.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Push { pub expect: Option<Sha>, pub commit: Sha }

/// `POST /v1/libraries/:id/changes`: what changed from `from` (None: nothing)
/// to `to` (left out: the head), with up to `budget` bytes of contents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesFrom {
    pub from: Option<Sha>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Sha>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<u64>,
}

/// The first line of the answer to `/changes`; the contents of changed files
/// follow in the batch framing, smallest first, as many as fit. `changes`
/// None: the service won't work it out (`from` isn't stored, or the
/// difference is too big): compare the trees here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes { pub head: Head, pub to: Option<Sha>, pub changes: Option<Vec<ChangedFile>> }

/// The live feed opened with `?caps=changes` sends another device's head move
/// as a binary message: `/changes`' answer from the head's parent `from` to it,
/// so the pull it sets off needs no request (the plain [`Live::Head`] when it
/// would be past about 1 MB).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fed { pub from: Option<Sha>, #[serde(flatten)] pub changes: Changes }
pub const CAPS_CHANGES: &str = "changes";
pub const CAPS_PEERS: &str = "peers";

/// A file that differs: its blob id before and after (None: not there), the new side's size and chunk list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub before: Option<Sha>,
    pub sha: Option<Sha>,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunks: Option<Sha>,
}

/// `GET /v1/libraries/:id/log?before=<seq>&limit=`, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Log { pub commits: Vec<LogEntry> }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub seq: u64,
    pub commit: Sha,
    pub parent: Option<Sha>,
    pub time: u64,
    pub device_name: String,
    pub message: String,
}

/// `POST /v1/libraries/:id/history` with `{"path": …}`, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct History { pub versions: Vec<FileVersion> }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileVersion {
    pub commit: Sha,
    /// None: removed in this commit.
    pub sha: Option<Sha>,
    pub size: u64,
    pub time: u64,
    pub device_name: String,
}

/// `POST /v1/libraries/:id/restore` → [`Head`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Restore { pub commit: Sha }

/// `POST /v1/objects/missing` and `/v1/objects/batch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shas { pub shas: Vec<Sha> }

/// The answer to `/v1/objects/missing`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing { pub missing: Vec<Sha> }

/// `GET /v1/status`, no sign-in needed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub ok: bool,
    pub protocol: u32,
    /// Older protocols get `upgrade_required`.
    pub min_protocol: u32,
    /// Apps older than this are asked to update, when set.
    #[serde(default)]
    pub min_app: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    /// `selfhost` on a server someone deployed on their own Cloudflare account (cloud-self-host.md).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerInfo>,
    /// End-to-end encryption on this service (cloud-e2ee.md §11): `off` (older services say nothing), `opt-in`, `default`.
    #[serde(default)]
    pub e2ee: Option<String>,
}

impl Status {
    pub fn self_hosted(&self) -> bool { self.mode.as_deref() == Some("selfhost") }
}

/// A self-hosted server (`Status::server`): the code's version, where files are kept (`do`: Durable
/// Objects, `r2`), the region its data went to, whether a key is set (`set`, `weak`, `missing`), the space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo { pub version: String, pub storage: String, pub region: String, pub key: String, pub quota: u64 }

/// `POST /v1/auth/pair` (self-hosted): the server key or a one-time pairing code (`qp_…`), for a session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairSignIn { pub secret: String, pub device_id: String, pub device_name: String, pub platform: String }

/// `POST /v1/pair`: a code for another device, the link carrying it, when it stops working (ms).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCode { pub code: String, pub link: String, pub expires: u64 }

/// `POST /v1/selfhost/key`: the new server key (shown once) and its link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewKey { pub key: String, pub link: String }

/// A message on `GET /v1/libraries/:id/live` (a WebSocket).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Live {
    /// The head moved (to all but the device that moved it).
    Head { commit: Option<Sha>, seq: u64 },
    Ping,
    Pong,
    /// How many other devices have the feed open (asked with [`CAPS_PEERS`]): when it opens and as they come and go.
    Peers { devices: u32 },
}

// ------------------------------------------------------------ the batch download's framing

/// `/v1/objects/upload` takes objects in the same framing, and
/// `/v1/objects/batch` answers with the objects back to back, each as a
/// line `<sha> <kind> <length>\n` and its bytes. Objects it doesn't have,
/// or that didn't fit in [`MAX_BATCH_BYTES`], are left out: ask again.
pub fn encode_batch(objects: &[(&str, super::Kind, &[u8])]) -> Vec<u8> {
    let mut out = vec![];
    for (sha, kind, bytes) in objects {
        out.extend_from_slice(format!("{sha} {} {}\n", kind.name(), bytes.len()).as_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

/// A line of JSON, then objects in the batch framing: `/commit`'s body and `/changes`' answer.
pub fn encode_framed(head: &impl Serialize, objects: &[(&str, super::Kind, &[u8])]) -> Vec<u8> {
    let mut out = serde_json::to_vec(head).expect("a request encodes");
    out.push(b'\n');
    out.extend(encode_batch(objects));
    out
}

pub fn decode_framed<T: serde::de::DeserializeOwned>(b: &[u8]) -> Result<(T, Vec<(Sha, super::Kind, Vec<u8>)>), Error> {
    let nl = b.iter().position(|&c| c == b'\n').ok_or_else(|| Error::Other("bad framing".into()))?;
    let head = serde_json::from_slice(&b[..nl]).map_err(|e| Error::Other(format!("bad framing: {e}")))?;
    Ok((head, decode_batch(&b[nl + 1..])?))
}

pub fn decode_batch(mut b: &[u8]) -> Result<Vec<(Sha, super::Kind, Vec<u8>)>, Error> {
    let bad = || Error::Other("bad batch response".into());
    let mut out = vec![];
    while !b.is_empty() {
        let nl = b.iter().position(|&c| c == b'\n').ok_or_else(bad)?;
        let line = std::str::from_utf8(&b[..nl]).map_err(|_| bad())?;
        let mut parts = line.split(' ');
        let (Some(sha), Some(kind), Some(len), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err(bad()) };
        let kind = super::Kind::parse(kind).ok_or_else(bad)?;
        let len: usize = len.parse().map_err(|_| bad())?;
        let body = b.get(nl + 1..nl + 1 + len).ok_or_else(bad)?;
        out.push((sha.to_string(), kind, body.to_vec()));
        b = &b[nl + 1 + len..];
    }
    Ok(out)
}
