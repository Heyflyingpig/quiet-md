// Quiet's self-hosted sync server, built by cloud/scripts/build-selfhost.mjs from cloud/api; don't edit.
// Source: https://github.com/s1dashu/quiet-md/tree/main/cloud — docs/design/cloud-self-host.md
var __defProp = Object.defineProperty;
var __name = (target, value) => __defProp(target, "name", { value, configurable: true });

// src/index.ts
import { WorkerEntrypoint } from "cloudflare:workers";

// ../shared/protocol.json
var protocol_default = {
  protocol: 3,
  object_version: 1,
  format: 6,
  chunk_threshold: 33554432,
  chunk_size: 8388608,
  max_request_bytes: 33554432,
  max_file_bytes: 1073741824,
  quota_bytes: 2147483648,
  max_files_per_library: 5e5,
  max_shas_per_request: 1e3,
  max_batch_bytes: 16777216,
  max_upload_objects: 40,
  max_inline_bytes: 8388608,
  requests_per_minute: 600,
  upload_bytes_per_hour: 2147483648,
  commits_per_window: 20,
  commit_window_seconds: 10,
  auth_per_ip_per_minute: 20,
  headers: { protocol: "Quiet-Protocol", app: "Quiet-App", object: "Quiet-Object" },
  errors: {
    bad_request: 400,
    bad_object: 400,
    unauthorized: 401,
    forbidden: 403,
    closed_beta: 403,
    not_found: 404,
    head_moved: 409,
    missing_objects: 409,
    gone: 410,
    too_large: 413,
    quota_exceeded: 413,
    upgrade_required: 426,
    rate_limited: 429,
    internal: 500,
    unavailable: 503
  }
};

// ../shared/api.ts
var P = protocol_default;
var H = protocol_default.headers;
var EMAIL_CODE_WRONG = "that code isn't right";
var EMAIL_CODE_EXPIRED = "that code has expired or was used; ask for a new one";
var LINK_IN_USE = "it signs in to another Quiet account that has folders";
var LINK_HAS_ONE = "this account already signs in with another account of that kind";
var CAPS_CHANGES = "changes";
var CAPS_PEERS = "peers";
function encodeFramed(head, objects) {
  const h = new TextEncoder().encode(JSON.stringify(head) + "\n"), b = encodeBatch(objects);
  const out = new Uint8Array(h.length + b.length);
  out.set(h);
  out.set(b, h.length);
  return out;
}
__name(encodeFramed, "encodeFramed");
function decodeFramed(b) {
  const nl = b.indexOf(10);
  if (nl < 0) throw new Error("bad framing");
  let head;
  try {
    head = JSON.parse(new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(b.subarray(0, nl)));
  } catch {
    throw new Error("bad framing");
  }
  return [head, decodeBatch(b.subarray(nl + 1))];
}
__name(decodeFramed, "decodeFramed");
function encodeBatch(objects) {
  const enc3 = new TextEncoder();
  const parts = objects.flatMap(([sha, kind, b]) => [enc3.encode(`${sha} ${kind} ${b.length}
`), b]);
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}
__name(encodeBatch, "encodeBatch");
function decodeBatch(b) {
  const dec2 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });
  const out = [];
  let at = 0;
  while (at < b.length) {
    const nl = b.indexOf(10, at);
    if (nl < 0) throw new Error("bad framing");
    const [sha, kind, len, extra] = dec2.decode(b.subarray(at, nl)).split(" ");
    const n = Number(len);
    if (extra !== void 0 || !["blob", "tree", "commit", "chunks"].includes(kind) || !Number.isSafeInteger(n) || n < 0 || nl + 1 + n > b.length) throw new Error("bad framing");
    out.push([sha, kind, b.subarray(nl + 1, nl + 1 + n)]);
    at = nl + 1 + n;
  }
  return out;
}
__name(decodeBatch, "decodeBatch");

// ../shared/objects.ts
var KINDS = ["blob", "tree", "commit", "chunks"];
var isKind = /* @__PURE__ */ __name((s) => KINDS.includes(s), "isKind");
var enc = new TextEncoder();
var dec = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });
async function objectSha(kind, bytes) {
  const head = enc.encode(`${kind} ${bytes.length}\0`);
  const all2 = new Uint8Array(head.length + bytes.length);
  all2.set(head);
  all2.set(bytes, head.length);
  const d = new Uint8Array(await crypto.subtle.digest("SHA-1", all2));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}
__name(objectSha, "objectSha");
var isSha = /* @__PURE__ */ __name((s) => typeof s === "string" && /^[0-9a-f]{40}$/.test(s), "isSha");
var validName = /* @__PURE__ */ __name((n) => typeof n === "string" && n !== "" && n !== "." && n !== ".." && !/[\/\0]/.test(n), "validName");
function compareNames(a, b) {
  const x = enc.encode(a), y = enc.encode(b);
  for (let i = 0; i < Math.min(x.length, y.length); i++) if (x[i] !== y[i]) return x[i] - y[i];
  return x.length - y.length;
}
__name(compareNames, "compareNames");
var BadObject = class extends Error {
  static {
    __name(this, "BadObject");
  }
};
function decodeTree(bytes) {
  let items;
  try {
    items = JSON.parse(dec.decode(bytes));
  } catch {
    throw new BadObject("tree isn't JSON");
  }
  if (!Array.isArray(items)) throw new BadObject("tree isn't a list");
  let last = null;
  for (const it of items) {
    const file = it?.kind === "file";
    const ok = it && typeof it === "object" && validName(it.name) && (file || it.kind === "dir") && isSha(it.sha) && (it.chunks === void 0 || file && isSha(it.chunks)) && (file ? Number.isSafeInteger(it.size) && it.size >= 0 : it.size === void 0) && (last === null || compareNames(last, it.name) < 0);
    if (!ok) throw new BadObject(`bad tree item ${JSON.stringify(it?.name)}`);
    last = it.name;
  }
  return items;
}
__name(decodeTree, "decodeTree");
function encodeCommit(c) {
  const { v, tree, parent, device, device_name, time, message: message2, enc: e, format, app } = c;
  return enc.encode(JSON.stringify({ v, tree, parent, device, device_name, time, message: message2, enc: e, format, app }));
}
__name(encodeCommit, "encodeCommit");
function decodeCommit(bytes) {
  let c;
  try {
    c = JSON.parse(dec.decode(bytes));
  } catch {
    throw new BadObject("commit isn't JSON");
  }
  const ok = c && Number.isSafeInteger(c.v) && isSha(c.tree) && (c.parent === null || isSha(c.parent)) && typeof c.device === "string" && typeof c.device_name === "string" && Number.isSafeInteger(c.time) && typeof c.message === "string" && typeof c.enc === "string" && Number.isSafeInteger(c.format) && typeof c.app === "string";
  if (!ok) throw new BadObject("bad commit");
  return c;
}
__name(decodeCommit, "decodeCommit");
function decodeChunks(bytes) {
  let c;
  try {
    c = JSON.parse(dec.decode(bytes));
  } catch {
    throw new BadObject("chunk list isn't JSON");
  }
  if (!c || !Number.isSafeInteger(c.size) || !isSha(c.sha) || !Array.isArray(c.chunks) || !c.chunks.every(isSha)) throw new BadObject("bad chunk list");
  return c;
}
__name(decodeChunks, "decodeChunks");
function stored(it) {
  if (it.chunks) return [it.chunks, "chunks"];
  return [it.sha, it.kind === "file" ? "blob" : "tree"];
}
__name(stored, "stored");
async function introduced(next, prev, fetch2, out = []) {
  if (next === prev) return out;
  out.push([next, "tree"]);
  const old = new Map((prev ? await fetch2(prev) : []).map((i) => [i.name, i]));
  for (const it of await fetch2(next)) {
    const b = old.get(it.name);
    if (b && b.kind === it.kind && b.sha === it.sha && b.size === it.size && b.chunks === it.chunks) continue;
    if (it.kind === "dir") await introduced(it.sha, b?.kind === "dir" ? b.sha : null, fetch2, out);
    else out.push(stored(it));
  }
  return out;
}
__name(introduced, "introduced");
async function diff(a, b, fetch2, prefix = "", out = []) {
  if (a === b) return out;
  const la = new Map((a ? await fetch2(a) : []).map((i) => [i.name, i]));
  const lb = new Map((b ? await fetch2(b) : []).map((i) => [i.name, i]));
  const names = [.../* @__PURE__ */ new Set([...la.keys(), ...lb.keys()])].sort(compareNames);
  for (const n of names) {
    const x = la.get(n) ?? null, y = lb.get(n) ?? null;
    if (x?.sha === y?.sha && x?.kind === y?.kind) continue;
    const path = prefix ? `${prefix}/${n}` : n;
    await diff(x?.kind === "dir" ? x.sha : null, y?.kind === "dir" ? y.sha : null, fetch2, path, out);
    const fx = x?.kind === "file" ? x : null, fy = y?.kind === "file" ? y : null;
    if (fx || fy) out.push([path, fx, fy]);
  }
  return out;
}
__name(diff, "diff");
var OBJECT_VERSION = protocol_default.object_version;
var MAGIC = [81, 88, 49, 0];
var KIND_BYTES = { 1: "blob", 2: "tree", 3: "commit", 4: "chunks" };
var ID_BYTES = 20;
var isSealed = /* @__PURE__ */ __name((b) => b.length >= 4 && MAGIC.every((m, i) => b[i] === m), "isSealed");
function parseEnvelope(b) {
  if (b.length < 11 || !isSealed(b)) throw new BadObject("not an encrypted object");
  const kind = KIND_BYTES[b[4]];
  if (!kind) throw new BadObject("an encrypted object of an unknown kind");
  const epoch2 = (b[5] << 24 | b[6] << 16 | b[7] << 8 | b[8]) >>> 0;
  const n = b[9] << 8 | b[10];
  const body2 = 11 + n * ID_BYTES;
  if (b.length < body2 + 24 + 16) throw new BadObject("an encrypted object cut short");
  const refs = [];
  for (let i = 0; i < n; i++) refs.push([...b.subarray(11 + i * ID_BYTES, 11 + (i + 1) * ID_BYTES)].map((x) => x.toString(16).padStart(2, "0")).join(""));
  return { kind, epoch: epoch2, refs };
}
__name(parseEnvelope, "parseEnvelope");
async function acceptable(kind, sha, bytes, sealed) {
  if (sealed && isSealed(bytes)) {
    try {
      return parseEnvelope(bytes).kind === kind;
    } catch {
      return false;
    }
  }
  return await objectSha(kind, bytes) === sha;
}
__name(acceptable, "acceptable");
async function introducedRefs(next, prev, refs) {
  const added = [], missing = [];
  const seen = /* @__PURE__ */ new Set();
  let fresh = [next], gone = prev ? [prev] : [];
  while (fresh.length) {
    const f = new Set(fresh), g = new Set(gone);
    const nf = fresh.filter((s) => !g.has(s) && !seen.has(s)), ng = gone.filter((s) => !f.has(s));
    const nextFresh = [], nextGone = [];
    for (const s of nf) {
      seen.add(s);
      added.push(s);
      const r = await refs(s);
      if (r === null) missing.push(s);
      else nextFresh.push(...r);
    }
    for (const s of ng) {
      const r = await refs(s);
      if (r) nextGone.push(...r);
    }
    fresh = [...new Set(nextFresh)];
    gone = [...new Set(nextGone)];
  }
  return { added, missing };
}
__name(introducedRefs, "introducedRefs");

// ../node_modules/jose/dist/webapi/lib/buffer_utils.js
var encoder = new TextEncoder();
var decoder = new TextDecoder();
var MAX_INT32 = 2 ** 32;
function concat(...buffers) {
  const size = buffers.reduce((acc, { length }) => acc + length, 0);
  const buf = new Uint8Array(size);
  let i = 0;
  for (const buffer of buffers) {
    buf.set(buffer, i);
    i += buffer.length;
  }
  return buf;
}
__name(concat, "concat");

// ../node_modules/jose/dist/webapi/lib/base64.js
function encodeBase64(input) {
  if (Uint8Array.prototype.toBase64) {
    return input.toBase64();
  }
  const CHUNK_SIZE = 32768;
  const arr = [];
  for (let i = 0; i < input.length; i += CHUNK_SIZE) {
    arr.push(String.fromCharCode.apply(null, input.subarray(i, i + CHUNK_SIZE)));
  }
  return btoa(arr.join(""));
}
__name(encodeBase64, "encodeBase64");
function decodeBase64(encoded) {
  if (Uint8Array.fromBase64) {
    return Uint8Array.fromBase64(encoded);
  }
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}
__name(decodeBase64, "decodeBase64");

// ../node_modules/jose/dist/webapi/util/base64url.js
function decode(input) {
  if (Uint8Array.fromBase64) {
    return Uint8Array.fromBase64(typeof input === "string" ? input : decoder.decode(input), {
      alphabet: "base64url"
    });
  }
  let encoded = input;
  if (encoded instanceof Uint8Array) {
    encoded = decoder.decode(encoded);
  }
  encoded = encoded.replace(/-/g, "+").replace(/_/g, "/").replace(/\s/g, "");
  try {
    return decodeBase64(encoded);
  } catch {
    throw new TypeError("The input to be decoded is not correctly encoded.");
  }
}
__name(decode, "decode");
function encode(input) {
  let unencoded = input;
  if (typeof unencoded === "string") {
    unencoded = encoder.encode(unencoded);
  }
  if (Uint8Array.prototype.toBase64) {
    return unencoded.toBase64({ alphabet: "base64url", omitPadding: true });
  }
  return encodeBase64(unencoded).replace(/=/g, "").replace(/\+/g, "-").replace(/\//g, "_");
}
__name(encode, "encode");

// ../node_modules/jose/dist/webapi/util/errors.js
var JOSEError = class extends Error {
  static {
    __name(this, "JOSEError");
  }
  static code = "ERR_JOSE_GENERIC";
  code = "ERR_JOSE_GENERIC";
  constructor(message2, options) {
    super(message2, options);
    this.name = this.constructor.name;
    Error.captureStackTrace?.(this, this.constructor);
  }
};
var JWTClaimValidationFailed = class extends JOSEError {
  static {
    __name(this, "JWTClaimValidationFailed");
  }
  static code = "ERR_JWT_CLAIM_VALIDATION_FAILED";
  code = "ERR_JWT_CLAIM_VALIDATION_FAILED";
  claim;
  reason;
  payload;
  constructor(message2, payload, claim2 = "unspecified", reason = "unspecified") {
    super(message2, { cause: { claim: claim2, reason, payload } });
    this.claim = claim2;
    this.reason = reason;
    this.payload = payload;
  }
};
var JWTExpired = class extends JOSEError {
  static {
    __name(this, "JWTExpired");
  }
  static code = "ERR_JWT_EXPIRED";
  code = "ERR_JWT_EXPIRED";
  claim;
  reason;
  payload;
  constructor(message2, payload, claim2 = "unspecified", reason = "unspecified") {
    super(message2, { cause: { claim: claim2, reason, payload } });
    this.claim = claim2;
    this.reason = reason;
    this.payload = payload;
  }
};
var JOSEAlgNotAllowed = class extends JOSEError {
  static {
    __name(this, "JOSEAlgNotAllowed");
  }
  static code = "ERR_JOSE_ALG_NOT_ALLOWED";
  code = "ERR_JOSE_ALG_NOT_ALLOWED";
};
var JOSENotSupported = class extends JOSEError {
  static {
    __name(this, "JOSENotSupported");
  }
  static code = "ERR_JOSE_NOT_SUPPORTED";
  code = "ERR_JOSE_NOT_SUPPORTED";
};
var JWSInvalid = class extends JOSEError {
  static {
    __name(this, "JWSInvalid");
  }
  static code = "ERR_JWS_INVALID";
  code = "ERR_JWS_INVALID";
};
var JWTInvalid = class extends JOSEError {
  static {
    __name(this, "JWTInvalid");
  }
  static code = "ERR_JWT_INVALID";
  code = "ERR_JWT_INVALID";
};
var JWKSInvalid = class extends JOSEError {
  static {
    __name(this, "JWKSInvalid");
  }
  static code = "ERR_JWKS_INVALID";
  code = "ERR_JWKS_INVALID";
};
var JWKSNoMatchingKey = class extends JOSEError {
  static {
    __name(this, "JWKSNoMatchingKey");
  }
  static code = "ERR_JWKS_NO_MATCHING_KEY";
  code = "ERR_JWKS_NO_MATCHING_KEY";
  constructor(message2 = "no applicable key found in the JSON Web Key Set", options) {
    super(message2, options);
  }
};
var JWKSMultipleMatchingKeys = class extends JOSEError {
  static {
    __name(this, "JWKSMultipleMatchingKeys");
  }
  [Symbol.asyncIterator];
  static code = "ERR_JWKS_MULTIPLE_MATCHING_KEYS";
  code = "ERR_JWKS_MULTIPLE_MATCHING_KEYS";
  constructor(message2 = "multiple matching keys found in the JSON Web Key Set", options) {
    super(message2, options);
  }
};
var JWKSTimeout = class extends JOSEError {
  static {
    __name(this, "JWKSTimeout");
  }
  static code = "ERR_JWKS_TIMEOUT";
  code = "ERR_JWKS_TIMEOUT";
  constructor(message2 = "request timed out", options) {
    super(message2, options);
  }
};
var JWSSignatureVerificationFailed = class extends JOSEError {
  static {
    __name(this, "JWSSignatureVerificationFailed");
  }
  static code = "ERR_JWS_SIGNATURE_VERIFICATION_FAILED";
  code = "ERR_JWS_SIGNATURE_VERIFICATION_FAILED";
  constructor(message2 = "signature verification failed", options) {
    super(message2, options);
  }
};

// ../node_modules/jose/dist/webapi/lib/crypto_key.js
function unusable(name, prop = "algorithm.name") {
  return new TypeError(`CryptoKey does not support this operation, its ${prop} must be ${name}`);
}
__name(unusable, "unusable");
function isAlgorithm(algorithm, name) {
  return algorithm.name === name;
}
__name(isAlgorithm, "isAlgorithm");
function getHashLength(hash) {
  return parseInt(hash.name.slice(4), 10);
}
__name(getHashLength, "getHashLength");
function getNamedCurve(alg) {
  switch (alg) {
    case "ES256":
      return "P-256";
    case "ES384":
      return "P-384";
    case "ES512":
      return "P-521";
    default:
      throw new Error("unreachable");
  }
}
__name(getNamedCurve, "getNamedCurve");
function checkUsage(key, usage) {
  if (usage && !key.usages.includes(usage)) {
    throw new TypeError(`CryptoKey does not support this operation, its usages must include ${usage}.`);
  }
}
__name(checkUsage, "checkUsage");
function checkSigCryptoKey(key, alg, usage) {
  switch (alg) {
    case "HS256":
    case "HS384":
    case "HS512": {
      if (!isAlgorithm(key.algorithm, "HMAC"))
        throw unusable("HMAC");
      const expected = parseInt(alg.slice(2), 10);
      const actual = getHashLength(key.algorithm.hash);
      if (actual !== expected)
        throw unusable(`SHA-${expected}`, "algorithm.hash");
      break;
    }
    case "RS256":
    case "RS384":
    case "RS512": {
      if (!isAlgorithm(key.algorithm, "RSASSA-PKCS1-v1_5"))
        throw unusable("RSASSA-PKCS1-v1_5");
      const expected = parseInt(alg.slice(2), 10);
      const actual = getHashLength(key.algorithm.hash);
      if (actual !== expected)
        throw unusable(`SHA-${expected}`, "algorithm.hash");
      break;
    }
    case "PS256":
    case "PS384":
    case "PS512": {
      if (!isAlgorithm(key.algorithm, "RSA-PSS"))
        throw unusable("RSA-PSS");
      const expected = parseInt(alg.slice(2), 10);
      const actual = getHashLength(key.algorithm.hash);
      if (actual !== expected)
        throw unusable(`SHA-${expected}`, "algorithm.hash");
      break;
    }
    case "Ed25519":
    case "EdDSA": {
      if (!isAlgorithm(key.algorithm, "Ed25519"))
        throw unusable("Ed25519");
      break;
    }
    case "ML-DSA-44":
    case "ML-DSA-65":
    case "ML-DSA-87": {
      if (!isAlgorithm(key.algorithm, alg))
        throw unusable(alg);
      break;
    }
    case "ES256":
    case "ES384":
    case "ES512": {
      if (!isAlgorithm(key.algorithm, "ECDSA"))
        throw unusable("ECDSA");
      const expected = getNamedCurve(alg);
      const actual = key.algorithm.namedCurve;
      if (actual !== expected)
        throw unusable(expected, "algorithm.namedCurve");
      break;
    }
    default:
      throw new TypeError("CryptoKey does not support this operation");
  }
  checkUsage(key, usage);
}
__name(checkSigCryptoKey, "checkSigCryptoKey");

// ../node_modules/jose/dist/webapi/lib/invalid_key_input.js
function message(msg, actual, ...types) {
  types = types.filter(Boolean);
  if (types.length > 2) {
    const last = types.pop();
    msg += `one of type ${types.join(", ")}, or ${last}.`;
  } else if (types.length === 2) {
    msg += `one of type ${types[0]} or ${types[1]}.`;
  } else {
    msg += `of type ${types[0]}.`;
  }
  if (actual == null) {
    msg += ` Received ${actual}`;
  } else if (typeof actual === "function" && actual.name) {
    msg += ` Received function ${actual.name}`;
  } else if (typeof actual === "object" && actual != null) {
    if (actual.constructor?.name) {
      msg += ` Received an instance of ${actual.constructor.name}`;
    }
  }
  return msg;
}
__name(message, "message");
var invalid_key_input_default = /* @__PURE__ */ __name((actual, ...types) => {
  return message("Key must be ", actual, ...types);
}, "default");
function withAlg(alg, actual, ...types) {
  return message(`Key for the ${alg} algorithm must be `, actual, ...types);
}
__name(withAlg, "withAlg");

// ../node_modules/jose/dist/webapi/lib/is_key_like.js
function isCryptoKey(key) {
  return key?.[Symbol.toStringTag] === "CryptoKey";
}
__name(isCryptoKey, "isCryptoKey");
function isKeyObject(key) {
  return key?.[Symbol.toStringTag] === "KeyObject";
}
__name(isKeyObject, "isKeyObject");
var is_key_like_default = /* @__PURE__ */ __name((key) => {
  return isCryptoKey(key) || isKeyObject(key);
}, "default");

// ../node_modules/jose/dist/webapi/lib/is_disjoint.js
var is_disjoint_default = /* @__PURE__ */ __name((...headers) => {
  const sources = headers.filter(Boolean);
  if (sources.length === 0 || sources.length === 1) {
    return true;
  }
  let acc;
  for (const header of sources) {
    const parameters = Object.keys(header);
    if (!acc || acc.size === 0) {
      acc = new Set(parameters);
      continue;
    }
    for (const parameter of parameters) {
      if (acc.has(parameter)) {
        return false;
      }
      acc.add(parameter);
    }
  }
  return true;
}, "default");

// ../node_modules/jose/dist/webapi/lib/is_object.js
function isObjectLike(value) {
  return typeof value === "object" && value !== null;
}
__name(isObjectLike, "isObjectLike");
var is_object_default = /* @__PURE__ */ __name((input) => {
  if (!isObjectLike(input) || Object.prototype.toString.call(input) !== "[object Object]") {
    return false;
  }
  if (Object.getPrototypeOf(input) === null) {
    return true;
  }
  let proto = input;
  while (Object.getPrototypeOf(proto) !== null) {
    proto = Object.getPrototypeOf(proto);
  }
  return Object.getPrototypeOf(input) === proto;
}, "default");

// ../node_modules/jose/dist/webapi/lib/check_key_length.js
var check_key_length_default = /* @__PURE__ */ __name((alg, key) => {
  if (alg.startsWith("RS") || alg.startsWith("PS")) {
    const { modulusLength } = key.algorithm;
    if (typeof modulusLength !== "number" || modulusLength < 2048) {
      throw new TypeError(`${alg} requires key modulusLength to be 2048 bits or larger`);
    }
  }
}, "default");

// ../node_modules/jose/dist/webapi/lib/asn1.js
var bytesEqual = /* @__PURE__ */ __name((a, b) => {
  if (a.byteLength !== b.length)
    return false;
  for (let i = 0; i < a.byteLength; i++) {
    if (a[i] !== b[i])
      return false;
  }
  return true;
}, "bytesEqual");
var createASN1State = /* @__PURE__ */ __name((data) => ({ data, pos: 0 }), "createASN1State");
var parseLength = /* @__PURE__ */ __name((state) => {
  const first = state.data[state.pos++];
  if (first & 128) {
    const lengthOfLen = first & 127;
    let length = 0;
    for (let i = 0; i < lengthOfLen; i++) {
      length = length << 8 | state.data[state.pos++];
    }
    return length;
  }
  return first;
}, "parseLength");
var expectTag = /* @__PURE__ */ __name((state, expectedTag, errorMessage) => {
  if (state.data[state.pos++] !== expectedTag) {
    throw new Error(errorMessage);
  }
}, "expectTag");
var getSubarray = /* @__PURE__ */ __name((state, length) => {
  const result = state.data.subarray(state.pos, state.pos + length);
  state.pos += length;
  return result;
}, "getSubarray");
var parseAlgorithmOID = /* @__PURE__ */ __name((state) => {
  expectTag(state, 6, "Expected algorithm OID");
  const oidLen = parseLength(state);
  return getSubarray(state, oidLen);
}, "parseAlgorithmOID");
function parsePKCS8Header(state) {
  expectTag(state, 48, "Invalid PKCS#8 structure");
  parseLength(state);
  expectTag(state, 2, "Expected version field");
  const verLen = parseLength(state);
  state.pos += verLen;
  expectTag(state, 48, "Expected algorithm identifier");
  const algIdLen = parseLength(state);
  const algIdStart = state.pos;
  return { algIdStart, algIdLength: algIdLen };
}
__name(parsePKCS8Header, "parsePKCS8Header");
var parseECAlgorithmIdentifier = /* @__PURE__ */ __name((state) => {
  const algOid = parseAlgorithmOID(state);
  if (bytesEqual(algOid, [43, 101, 110])) {
    return "X25519";
  }
  if (!bytesEqual(algOid, [42, 134, 72, 206, 61, 2, 1])) {
    throw new Error("Unsupported key algorithm");
  }
  expectTag(state, 6, "Expected curve OID");
  const curveOidLen = parseLength(state);
  const curveOid = getSubarray(state, curveOidLen);
  for (const { name, oid } of [
    { name: "P-256", oid: [42, 134, 72, 206, 61, 3, 1, 7] },
    { name: "P-384", oid: [43, 129, 4, 0, 34] },
    { name: "P-521", oid: [43, 129, 4, 0, 35] }
  ]) {
    if (bytesEqual(curveOid, oid)) {
      return name;
    }
  }
  throw new Error("Unsupported named curve");
}, "parseECAlgorithmIdentifier");
var genericImport = /* @__PURE__ */ __name(async (keyFormat, keyData, alg, options) => {
  let algorithm;
  let keyUsages;
  const isPublic = keyFormat === "spki";
  const getSigUsages = /* @__PURE__ */ __name(() => isPublic ? ["verify"] : ["sign"], "getSigUsages");
  const getEncUsages = /* @__PURE__ */ __name(() => isPublic ? ["encrypt", "wrapKey"] : ["decrypt", "unwrapKey"], "getEncUsages");
  switch (alg) {
    case "PS256":
    case "PS384":
    case "PS512":
      algorithm = { name: "RSA-PSS", hash: `SHA-${alg.slice(-3)}` };
      keyUsages = getSigUsages();
      break;
    case "RS256":
    case "RS384":
    case "RS512":
      algorithm = { name: "RSASSA-PKCS1-v1_5", hash: `SHA-${alg.slice(-3)}` };
      keyUsages = getSigUsages();
      break;
    case "RSA-OAEP":
    case "RSA-OAEP-256":
    case "RSA-OAEP-384":
    case "RSA-OAEP-512":
      algorithm = {
        name: "RSA-OAEP",
        hash: `SHA-${parseInt(alg.slice(-3), 10) || 1}`
      };
      keyUsages = getEncUsages();
      break;
    case "ES256":
    case "ES384":
    case "ES512": {
      const curveMap = { ES256: "P-256", ES384: "P-384", ES512: "P-521" };
      algorithm = { name: "ECDSA", namedCurve: curveMap[alg] };
      keyUsages = getSigUsages();
      break;
    }
    case "ECDH-ES":
    case "ECDH-ES+A128KW":
    case "ECDH-ES+A192KW":
    case "ECDH-ES+A256KW": {
      try {
        const namedCurve = options.getNamedCurve(keyData);
        algorithm = namedCurve === "X25519" ? { name: "X25519" } : { name: "ECDH", namedCurve };
      } catch (cause) {
        throw new JOSENotSupported("Invalid or unsupported key format");
      }
      keyUsages = isPublic ? [] : ["deriveBits"];
      break;
    }
    case "Ed25519":
    case "EdDSA":
      algorithm = { name: "Ed25519" };
      keyUsages = getSigUsages();
      break;
    case "ML-DSA-44":
    case "ML-DSA-65":
    case "ML-DSA-87":
      algorithm = { name: alg };
      keyUsages = getSigUsages();
      break;
    default:
      throw new JOSENotSupported('Invalid or unsupported "alg" (Algorithm) value');
  }
  return crypto.subtle.importKey(keyFormat, keyData, algorithm, options?.extractable ?? (isPublic ? true : false), keyUsages);
}, "genericImport");
var processPEMData = /* @__PURE__ */ __name((pem2, pattern) => {
  return decodeBase64(pem2.replace(pattern, ""));
}, "processPEMData");
var fromPKCS8 = /* @__PURE__ */ __name((pem2, alg, options) => {
  const keyData = processPEMData(pem2, /(?:-----(?:BEGIN|END) PRIVATE KEY-----|\s)/g);
  let opts = options;
  if (alg?.startsWith?.("ECDH-ES")) {
    opts ||= {};
    opts.getNamedCurve = (keyData2) => {
      const state = createASN1State(keyData2);
      parsePKCS8Header(state);
      return parseECAlgorithmIdentifier(state);
    };
  }
  return genericImport("pkcs8", keyData, alg, opts);
}, "fromPKCS8");

// ../node_modules/jose/dist/webapi/lib/jwk_to_key.js
function subtleMapping(jwk) {
  let algorithm;
  let keyUsages;
  switch (jwk.kty) {
    case "AKP": {
      switch (jwk.alg) {
        case "ML-DSA-44":
        case "ML-DSA-65":
        case "ML-DSA-87":
          algorithm = { name: jwk.alg };
          keyUsages = jwk.priv ? ["sign"] : ["verify"];
          break;
        default:
          throw new JOSENotSupported('Invalid or unsupported JWK "alg" (Algorithm) Parameter value');
      }
      break;
    }
    case "RSA": {
      switch (jwk.alg) {
        case "PS256":
        case "PS384":
        case "PS512":
          algorithm = { name: "RSA-PSS", hash: `SHA-${jwk.alg.slice(-3)}` };
          keyUsages = jwk.d ? ["sign"] : ["verify"];
          break;
        case "RS256":
        case "RS384":
        case "RS512":
          algorithm = { name: "RSASSA-PKCS1-v1_5", hash: `SHA-${jwk.alg.slice(-3)}` };
          keyUsages = jwk.d ? ["sign"] : ["verify"];
          break;
        case "RSA-OAEP":
        case "RSA-OAEP-256":
        case "RSA-OAEP-384":
        case "RSA-OAEP-512":
          algorithm = {
            name: "RSA-OAEP",
            hash: `SHA-${parseInt(jwk.alg.slice(-3), 10) || 1}`
          };
          keyUsages = jwk.d ? ["decrypt", "unwrapKey"] : ["encrypt", "wrapKey"];
          break;
        default:
          throw new JOSENotSupported('Invalid or unsupported JWK "alg" (Algorithm) Parameter value');
      }
      break;
    }
    case "EC": {
      switch (jwk.alg) {
        case "ES256":
          algorithm = { name: "ECDSA", namedCurve: "P-256" };
          keyUsages = jwk.d ? ["sign"] : ["verify"];
          break;
        case "ES384":
          algorithm = { name: "ECDSA", namedCurve: "P-384" };
          keyUsages = jwk.d ? ["sign"] : ["verify"];
          break;
        case "ES512":
          algorithm = { name: "ECDSA", namedCurve: "P-521" };
          keyUsages = jwk.d ? ["sign"] : ["verify"];
          break;
        case "ECDH-ES":
        case "ECDH-ES+A128KW":
        case "ECDH-ES+A192KW":
        case "ECDH-ES+A256KW":
          algorithm = { name: "ECDH", namedCurve: jwk.crv };
          keyUsages = jwk.d ? ["deriveBits"] : [];
          break;
        default:
          throw new JOSENotSupported('Invalid or unsupported JWK "alg" (Algorithm) Parameter value');
      }
      break;
    }
    case "OKP": {
      switch (jwk.alg) {
        case "Ed25519":
        case "EdDSA":
          algorithm = { name: "Ed25519" };
          keyUsages = jwk.d ? ["sign"] : ["verify"];
          break;
        case "ECDH-ES":
        case "ECDH-ES+A128KW":
        case "ECDH-ES+A192KW":
        case "ECDH-ES+A256KW":
          algorithm = { name: jwk.crv };
          keyUsages = jwk.d ? ["deriveBits"] : [];
          break;
        default:
          throw new JOSENotSupported('Invalid or unsupported JWK "alg" (Algorithm) Parameter value');
      }
      break;
    }
    default:
      throw new JOSENotSupported('Invalid or unsupported JWK "kty" (Key Type) Parameter value');
  }
  return { algorithm, keyUsages };
}
__name(subtleMapping, "subtleMapping");
var jwk_to_key_default = /* @__PURE__ */ __name(async (jwk) => {
  if (!jwk.alg) {
    throw new TypeError('"alg" argument is required when "jwk.alg" is not present');
  }
  const { algorithm, keyUsages } = subtleMapping(jwk);
  const keyData = { ...jwk };
  if (keyData.kty !== "AKP") {
    delete keyData.alg;
  }
  delete keyData.use;
  return crypto.subtle.importKey("jwk", keyData, algorithm, jwk.ext ?? (jwk.d || jwk.priv ? false : true), jwk.key_ops ?? keyUsages);
}, "default");

// ../node_modules/jose/dist/webapi/key/import.js
async function importPKCS8(pkcs8, alg, options) {
  if (typeof pkcs8 !== "string" || pkcs8.indexOf("-----BEGIN PRIVATE KEY-----") !== 0) {
    throw new TypeError('"pkcs8" must be PKCS#8 formatted string');
  }
  return fromPKCS8(pkcs8, alg, options);
}
__name(importPKCS8, "importPKCS8");
async function importJWK(jwk, alg, options) {
  if (!is_object_default(jwk)) {
    throw new TypeError("JWK must be an object");
  }
  let ext2;
  alg ??= jwk.alg;
  ext2 ??= options?.extractable ?? jwk.ext;
  switch (jwk.kty) {
    case "oct":
      if (typeof jwk.k !== "string" || !jwk.k) {
        throw new TypeError('missing "k" (Key Value) Parameter value');
      }
      return decode(jwk.k);
    case "RSA":
      if ("oth" in jwk && jwk.oth !== void 0) {
        throw new JOSENotSupported('RSA JWK "oth" (Other Primes Info) Parameter value is not supported');
      }
      return jwk_to_key_default({ ...jwk, alg, ext: ext2 });
    case "AKP": {
      if (typeof jwk.alg !== "string" || !jwk.alg) {
        throw new TypeError('missing "alg" (Algorithm) Parameter value');
      }
      if (alg !== void 0 && alg !== jwk.alg) {
        throw new TypeError("JWK alg and alg option value mismatch");
      }
      return jwk_to_key_default({ ...jwk, ext: ext2 });
    }
    case "EC":
    case "OKP":
      return jwk_to_key_default({ ...jwk, alg, ext: ext2 });
    default:
      throw new JOSENotSupported('Unsupported "kty" (Key Type) Parameter value');
  }
}
__name(importJWK, "importJWK");

// ../node_modules/jose/dist/webapi/lib/validate_crit.js
var validate_crit_default = /* @__PURE__ */ __name((Err, recognizedDefault, recognizedOption, protectedHeader, joseHeader) => {
  if (joseHeader.crit !== void 0 && protectedHeader?.crit === void 0) {
    throw new Err('"crit" (Critical) Header Parameter MUST be integrity protected');
  }
  if (!protectedHeader || protectedHeader.crit === void 0) {
    return /* @__PURE__ */ new Set();
  }
  if (!Array.isArray(protectedHeader.crit) || protectedHeader.crit.length === 0 || protectedHeader.crit.some((input) => typeof input !== "string" || input.length === 0)) {
    throw new Err('"crit" (Critical) Header Parameter MUST be an array of non-empty strings when present');
  }
  let recognized;
  if (recognizedOption !== void 0) {
    recognized = new Map([...Object.entries(recognizedOption), ...recognizedDefault.entries()]);
  } else {
    recognized = recognizedDefault;
  }
  for (const parameter of protectedHeader.crit) {
    if (!recognized.has(parameter)) {
      throw new JOSENotSupported(`Extension Header Parameter "${parameter}" is not recognized`);
    }
    if (joseHeader[parameter] === void 0) {
      throw new Err(`Extension Header Parameter "${parameter}" is missing`);
    }
    if (recognized.get(parameter) && protectedHeader[parameter] === void 0) {
      throw new Err(`Extension Header Parameter "${parameter}" MUST be integrity protected`);
    }
  }
  return new Set(protectedHeader.crit);
}, "default");

// ../node_modules/jose/dist/webapi/lib/validate_algorithms.js
var validate_algorithms_default = /* @__PURE__ */ __name((option, algorithms) => {
  if (algorithms !== void 0 && (!Array.isArray(algorithms) || algorithms.some((s) => typeof s !== "string"))) {
    throw new TypeError(`"${option}" option must be an array of strings`);
  }
  if (!algorithms) {
    return void 0;
  }
  return new Set(algorithms);
}, "default");

// ../node_modules/jose/dist/webapi/lib/is_jwk.js
function isJWK(key) {
  return is_object_default(key) && typeof key.kty === "string";
}
__name(isJWK, "isJWK");
function isPrivateJWK(key) {
  return key.kty !== "oct" && (key.kty === "AKP" && typeof key.priv === "string" || typeof key.d === "string");
}
__name(isPrivateJWK, "isPrivateJWK");
function isPublicJWK(key) {
  return key.kty !== "oct" && typeof key.d === "undefined" && typeof key.priv === "undefined";
}
__name(isPublicJWK, "isPublicJWK");
function isSecretJWK(key) {
  return key.kty === "oct" && typeof key.k === "string";
}
__name(isSecretJWK, "isSecretJWK");

// ../node_modules/jose/dist/webapi/lib/normalize_key.js
var cache;
var handleJWK = /* @__PURE__ */ __name(async (key, jwk, alg, freeze = false) => {
  cache ||= /* @__PURE__ */ new WeakMap();
  let cached = cache.get(key);
  if (cached?.[alg]) {
    return cached[alg];
  }
  const cryptoKey = await jwk_to_key_default({ ...jwk, alg });
  if (freeze)
    Object.freeze(key);
  if (!cached) {
    cache.set(key, { [alg]: cryptoKey });
  } else {
    cached[alg] = cryptoKey;
  }
  return cryptoKey;
}, "handleJWK");
var handleKeyObject = /* @__PURE__ */ __name((keyObject, alg) => {
  cache ||= /* @__PURE__ */ new WeakMap();
  let cached = cache.get(keyObject);
  if (cached?.[alg]) {
    return cached[alg];
  }
  const isPublic = keyObject.type === "public";
  const extractable = isPublic ? true : false;
  let cryptoKey;
  if (keyObject.asymmetricKeyType === "x25519") {
    switch (alg) {
      case "ECDH-ES":
      case "ECDH-ES+A128KW":
      case "ECDH-ES+A192KW":
      case "ECDH-ES+A256KW":
        break;
      default:
        throw new TypeError("given KeyObject instance cannot be used for this algorithm");
    }
    cryptoKey = keyObject.toCryptoKey(keyObject.asymmetricKeyType, extractable, isPublic ? [] : ["deriveBits"]);
  }
  if (keyObject.asymmetricKeyType === "ed25519") {
    if (alg !== "EdDSA" && alg !== "Ed25519") {
      throw new TypeError("given KeyObject instance cannot be used for this algorithm");
    }
    cryptoKey = keyObject.toCryptoKey(keyObject.asymmetricKeyType, extractable, [
      isPublic ? "verify" : "sign"
    ]);
  }
  switch (keyObject.asymmetricKeyType) {
    case "ml-dsa-44":
    case "ml-dsa-65":
    case "ml-dsa-87": {
      if (alg !== keyObject.asymmetricKeyType.toUpperCase()) {
        throw new TypeError("given KeyObject instance cannot be used for this algorithm");
      }
      cryptoKey = keyObject.toCryptoKey(keyObject.asymmetricKeyType, extractable, [
        isPublic ? "verify" : "sign"
      ]);
    }
  }
  if (keyObject.asymmetricKeyType === "rsa") {
    let hash;
    switch (alg) {
      case "RSA-OAEP":
        hash = "SHA-1";
        break;
      case "RS256":
      case "PS256":
      case "RSA-OAEP-256":
        hash = "SHA-256";
        break;
      case "RS384":
      case "PS384":
      case "RSA-OAEP-384":
        hash = "SHA-384";
        break;
      case "RS512":
      case "PS512":
      case "RSA-OAEP-512":
        hash = "SHA-512";
        break;
      default:
        throw new TypeError("given KeyObject instance cannot be used for this algorithm");
    }
    if (alg.startsWith("RSA-OAEP")) {
      return keyObject.toCryptoKey({
        name: "RSA-OAEP",
        hash
      }, extractable, isPublic ? ["encrypt"] : ["decrypt"]);
    }
    cryptoKey = keyObject.toCryptoKey({
      name: alg.startsWith("PS") ? "RSA-PSS" : "RSASSA-PKCS1-v1_5",
      hash
    }, extractable, [isPublic ? "verify" : "sign"]);
  }
  if (keyObject.asymmetricKeyType === "ec") {
    const nist = /* @__PURE__ */ new Map([
      ["prime256v1", "P-256"],
      ["secp384r1", "P-384"],
      ["secp521r1", "P-521"]
    ]);
    const namedCurve = nist.get(keyObject.asymmetricKeyDetails?.namedCurve);
    if (!namedCurve) {
      throw new TypeError("given KeyObject instance cannot be used for this algorithm");
    }
    if (alg === "ES256" && namedCurve === "P-256") {
      cryptoKey = keyObject.toCryptoKey({
        name: "ECDSA",
        namedCurve
      }, extractable, [isPublic ? "verify" : "sign"]);
    }
    if (alg === "ES384" && namedCurve === "P-384") {
      cryptoKey = keyObject.toCryptoKey({
        name: "ECDSA",
        namedCurve
      }, extractable, [isPublic ? "verify" : "sign"]);
    }
    if (alg === "ES512" && namedCurve === "P-521") {
      cryptoKey = keyObject.toCryptoKey({
        name: "ECDSA",
        namedCurve
      }, extractable, [isPublic ? "verify" : "sign"]);
    }
    if (alg.startsWith("ECDH-ES")) {
      cryptoKey = keyObject.toCryptoKey({
        name: "ECDH",
        namedCurve
      }, extractable, isPublic ? [] : ["deriveBits"]);
    }
  }
  if (!cryptoKey) {
    throw new TypeError("given KeyObject instance cannot be used for this algorithm");
  }
  if (!cached) {
    cache.set(keyObject, { [alg]: cryptoKey });
  } else {
    cached[alg] = cryptoKey;
  }
  return cryptoKey;
}, "handleKeyObject");
var normalize_key_default = /* @__PURE__ */ __name(async (key, alg) => {
  if (key instanceof Uint8Array) {
    return key;
  }
  if (isCryptoKey(key)) {
    return key;
  }
  if (isKeyObject(key)) {
    if (key.type === "secret") {
      return key.export();
    }
    if ("toCryptoKey" in key && typeof key.toCryptoKey === "function") {
      try {
        return handleKeyObject(key, alg);
      } catch (err) {
        if (err instanceof TypeError) {
          throw err;
        }
      }
    }
    let jwk = key.export({ format: "jwk" });
    return handleJWK(key, jwk, alg);
  }
  if (isJWK(key)) {
    if (key.k) {
      return decode(key.k);
    }
    return handleJWK(key, key, alg, true);
  }
  throw new Error("unreachable");
}, "default");

// ../node_modules/jose/dist/webapi/lib/check_key_type.js
var tag = /* @__PURE__ */ __name((key) => key?.[Symbol.toStringTag], "tag");
var jwkMatchesOp = /* @__PURE__ */ __name((alg, key, usage) => {
  if (key.use !== void 0) {
    let expected;
    switch (usage) {
      case "sign":
      case "verify":
        expected = "sig";
        break;
      case "encrypt":
      case "decrypt":
        expected = "enc";
        break;
    }
    if (key.use !== expected) {
      throw new TypeError(`Invalid key for this operation, its "use" must be "${expected}" when present`);
    }
  }
  if (key.alg !== void 0 && key.alg !== alg) {
    throw new TypeError(`Invalid key for this operation, its "alg" must be "${alg}" when present`);
  }
  if (Array.isArray(key.key_ops)) {
    let expectedKeyOp;
    switch (true) {
      case (usage === "sign" || usage === "verify"):
      case alg === "dir":
      case alg.includes("CBC-HS"):
        expectedKeyOp = usage;
        break;
      case alg.startsWith("PBES2"):
        expectedKeyOp = "deriveBits";
        break;
      case /^A\d{3}(?:GCM)?(?:KW)?$/.test(alg):
        if (!alg.includes("GCM") && alg.endsWith("KW")) {
          expectedKeyOp = usage === "encrypt" ? "wrapKey" : "unwrapKey";
        } else {
          expectedKeyOp = usage;
        }
        break;
      case (usage === "encrypt" && alg.startsWith("RSA")):
        expectedKeyOp = "wrapKey";
        break;
      case usage === "decrypt":
        expectedKeyOp = alg.startsWith("RSA") ? "unwrapKey" : "deriveBits";
        break;
    }
    if (expectedKeyOp && key.key_ops?.includes?.(expectedKeyOp) === false) {
      throw new TypeError(`Invalid key for this operation, its "key_ops" must include "${expectedKeyOp}" when present`);
    }
  }
  return true;
}, "jwkMatchesOp");
var symmetricTypeCheck = /* @__PURE__ */ __name((alg, key, usage) => {
  if (key instanceof Uint8Array)
    return;
  if (isJWK(key)) {
    if (isSecretJWK(key) && jwkMatchesOp(alg, key, usage))
      return;
    throw new TypeError(`JSON Web Key for symmetric algorithms must have JWK "kty" (Key Type) equal to "oct" and the JWK "k" (Key Value) present`);
  }
  if (!is_key_like_default(key)) {
    throw new TypeError(withAlg(alg, key, "CryptoKey", "KeyObject", "JSON Web Key", "Uint8Array"));
  }
  if (key.type !== "secret") {
    throw new TypeError(`${tag(key)} instances for symmetric algorithms must be of type "secret"`);
  }
}, "symmetricTypeCheck");
var asymmetricTypeCheck = /* @__PURE__ */ __name((alg, key, usage) => {
  if (isJWK(key)) {
    switch (usage) {
      case "decrypt":
      case "sign":
        if (isPrivateJWK(key) && jwkMatchesOp(alg, key, usage))
          return;
        throw new TypeError(`JSON Web Key for this operation be a private JWK`);
      case "encrypt":
      case "verify":
        if (isPublicJWK(key) && jwkMatchesOp(alg, key, usage))
          return;
        throw new TypeError(`JSON Web Key for this operation be a public JWK`);
    }
  }
  if (!is_key_like_default(key)) {
    throw new TypeError(withAlg(alg, key, "CryptoKey", "KeyObject", "JSON Web Key"));
  }
  if (key.type === "secret") {
    throw new TypeError(`${tag(key)} instances for asymmetric algorithms must not be of type "secret"`);
  }
  if (key.type === "public") {
    switch (usage) {
      case "sign":
        throw new TypeError(`${tag(key)} instances for asymmetric algorithm signing must be of type "private"`);
      case "decrypt":
        throw new TypeError(`${tag(key)} instances for asymmetric algorithm decryption must be of type "private"`);
      default:
        break;
    }
  }
  if (key.type === "private") {
    switch (usage) {
      case "verify":
        throw new TypeError(`${tag(key)} instances for asymmetric algorithm verifying must be of type "public"`);
      case "encrypt":
        throw new TypeError(`${tag(key)} instances for asymmetric algorithm encryption must be of type "public"`);
      default:
        break;
    }
  }
}, "asymmetricTypeCheck");
var check_key_type_default = /* @__PURE__ */ __name((alg, key, usage) => {
  const symmetric = alg.startsWith("HS") || alg === "dir" || alg.startsWith("PBES2") || /^A(?:128|192|256)(?:GCM)?(?:KW)?$/.test(alg) || /^A(?:128|192|256)CBC-HS(?:256|384|512)$/.test(alg);
  if (symmetric) {
    symmetricTypeCheck(alg, key, usage);
  } else {
    asymmetricTypeCheck(alg, key, usage);
  }
}, "default");

// ../node_modules/jose/dist/webapi/lib/subtle_dsa.js
var subtle_dsa_default = /* @__PURE__ */ __name((alg, algorithm) => {
  const hash = `SHA-${alg.slice(-3)}`;
  switch (alg) {
    case "HS256":
    case "HS384":
    case "HS512":
      return { hash, name: "HMAC" };
    case "PS256":
    case "PS384":
    case "PS512":
      return { hash, name: "RSA-PSS", saltLength: parseInt(alg.slice(-3), 10) >> 3 };
    case "RS256":
    case "RS384":
    case "RS512":
      return { hash, name: "RSASSA-PKCS1-v1_5" };
    case "ES256":
    case "ES384":
    case "ES512":
      return { hash, name: "ECDSA", namedCurve: algorithm.namedCurve };
    case "Ed25519":
    case "EdDSA":
      return { name: "Ed25519" };
    case "ML-DSA-44":
    case "ML-DSA-65":
    case "ML-DSA-87":
      return { name: alg };
    default:
      throw new JOSENotSupported(`alg ${alg} is not supported either by JOSE or your javascript runtime`);
  }
}, "default");

// ../node_modules/jose/dist/webapi/lib/get_sign_verify_key.js
var get_sign_verify_key_default = /* @__PURE__ */ __name(async (alg, key, usage) => {
  if (key instanceof Uint8Array) {
    if (!alg.startsWith("HS")) {
      throw new TypeError(invalid_key_input_default(key, "CryptoKey", "KeyObject", "JSON Web Key"));
    }
    return crypto.subtle.importKey("raw", key, { hash: `SHA-${alg.slice(-3)}`, name: "HMAC" }, false, [usage]);
  }
  checkSigCryptoKey(key, alg, usage);
  return key;
}, "default");

// ../node_modules/jose/dist/webapi/lib/verify.js
var verify_default = /* @__PURE__ */ __name(async (alg, key, signature, data) => {
  const cryptoKey = await get_sign_verify_key_default(alg, key, "verify");
  check_key_length_default(alg, cryptoKey);
  const algorithm = subtle_dsa_default(alg, cryptoKey.algorithm);
  try {
    return await crypto.subtle.verify(algorithm, cryptoKey, signature, data);
  } catch {
    return false;
  }
}, "default");

// ../node_modules/jose/dist/webapi/jws/flattened/verify.js
async function flattenedVerify(jws, key, options) {
  if (!is_object_default(jws)) {
    throw new JWSInvalid("Flattened JWS must be an object");
  }
  if (jws.protected === void 0 && jws.header === void 0) {
    throw new JWSInvalid('Flattened JWS must have either of the "protected" or "header" members');
  }
  if (jws.protected !== void 0 && typeof jws.protected !== "string") {
    throw new JWSInvalid("JWS Protected Header incorrect type");
  }
  if (jws.payload === void 0) {
    throw new JWSInvalid("JWS Payload missing");
  }
  if (typeof jws.signature !== "string") {
    throw new JWSInvalid("JWS Signature missing or incorrect type");
  }
  if (jws.header !== void 0 && !is_object_default(jws.header)) {
    throw new JWSInvalid("JWS Unprotected Header incorrect type");
  }
  let parsedProt = {};
  if (jws.protected) {
    try {
      const protectedHeader = decode(jws.protected);
      parsedProt = JSON.parse(decoder.decode(protectedHeader));
    } catch {
      throw new JWSInvalid("JWS Protected Header is invalid");
    }
  }
  if (!is_disjoint_default(parsedProt, jws.header)) {
    throw new JWSInvalid("JWS Protected and JWS Unprotected Header Parameter names must be disjoint");
  }
  const joseHeader = {
    ...parsedProt,
    ...jws.header
  };
  const extensions = validate_crit_default(JWSInvalid, /* @__PURE__ */ new Map([["b64", true]]), options?.crit, parsedProt, joseHeader);
  let b642 = true;
  if (extensions.has("b64")) {
    b642 = parsedProt.b64;
    if (typeof b642 !== "boolean") {
      throw new JWSInvalid('The "b64" (base64url-encode payload) Header Parameter must be a boolean');
    }
  }
  const { alg } = joseHeader;
  if (typeof alg !== "string" || !alg) {
    throw new JWSInvalid('JWS "alg" (Algorithm) Header Parameter missing or invalid');
  }
  const algorithms = options && validate_algorithms_default("algorithms", options.algorithms);
  if (algorithms && !algorithms.has(alg)) {
    throw new JOSEAlgNotAllowed('"alg" (Algorithm) Header Parameter value not allowed');
  }
  if (b642) {
    if (typeof jws.payload !== "string") {
      throw new JWSInvalid("JWS Payload must be a string");
    }
  } else if (typeof jws.payload !== "string" && !(jws.payload instanceof Uint8Array)) {
    throw new JWSInvalid("JWS Payload must be a string or an Uint8Array instance");
  }
  let resolvedKey = false;
  if (typeof key === "function") {
    key = await key(parsedProt, jws);
    resolvedKey = true;
  }
  check_key_type_default(alg, key, "verify");
  const data = concat(encoder.encode(jws.protected ?? ""), encoder.encode("."), typeof jws.payload === "string" ? encoder.encode(jws.payload) : jws.payload);
  let signature;
  try {
    signature = decode(jws.signature);
  } catch {
    throw new JWSInvalid("Failed to base64url decode the signature");
  }
  const k = await normalize_key_default(key, alg);
  const verified = await verify_default(alg, k, signature, data);
  if (!verified) {
    throw new JWSSignatureVerificationFailed();
  }
  let payload;
  if (b642) {
    try {
      payload = decode(jws.payload);
    } catch {
      throw new JWSInvalid("Failed to base64url decode the payload");
    }
  } else if (typeof jws.payload === "string") {
    payload = encoder.encode(jws.payload);
  } else {
    payload = jws.payload;
  }
  const result = { payload };
  if (jws.protected !== void 0) {
    result.protectedHeader = parsedProt;
  }
  if (jws.header !== void 0) {
    result.unprotectedHeader = jws.header;
  }
  if (resolvedKey) {
    return { ...result, key: k };
  }
  return result;
}
__name(flattenedVerify, "flattenedVerify");

// ../node_modules/jose/dist/webapi/jws/compact/verify.js
async function compactVerify(jws, key, options) {
  if (jws instanceof Uint8Array) {
    jws = decoder.decode(jws);
  }
  if (typeof jws !== "string") {
    throw new JWSInvalid("Compact JWS must be a string or Uint8Array");
  }
  const { 0: protectedHeader, 1: payload, 2: signature, length } = jws.split(".");
  if (length !== 3) {
    throw new JWSInvalid("Invalid Compact JWS");
  }
  const verified = await flattenedVerify({ payload, protected: protectedHeader, signature }, key, options);
  const result = { payload: verified.payload, protectedHeader: verified.protectedHeader };
  if (typeof key === "function") {
    return { ...result, key: verified.key };
  }
  return result;
}
__name(compactVerify, "compactVerify");

// ../node_modules/jose/dist/webapi/lib/epoch.js
var epoch_default = /* @__PURE__ */ __name((date) => Math.floor(date.getTime() / 1e3), "default");

// ../node_modules/jose/dist/webapi/lib/secs.js
var minute = 60;
var hour = minute * 60;
var day = hour * 24;
var week = day * 7;
var year = day * 365.25;
var REGEX = /^(\+|\-)? ?(\d+|\d+\.\d+) ?(seconds?|secs?|s|minutes?|mins?|m|hours?|hrs?|h|days?|d|weeks?|w|years?|yrs?|y)(?: (ago|from now))?$/i;
var secs_default = /* @__PURE__ */ __name((str) => {
  const matched = REGEX.exec(str);
  if (!matched || matched[4] && matched[1]) {
    throw new TypeError("Invalid time period format");
  }
  const value = parseFloat(matched[2]);
  const unit = matched[3].toLowerCase();
  let numericDate;
  switch (unit) {
    case "sec":
    case "secs":
    case "second":
    case "seconds":
    case "s":
      numericDate = Math.round(value);
      break;
    case "minute":
    case "minutes":
    case "min":
    case "mins":
    case "m":
      numericDate = Math.round(value * minute);
      break;
    case "hour":
    case "hours":
    case "hr":
    case "hrs":
    case "h":
      numericDate = Math.round(value * hour);
      break;
    case "day":
    case "days":
    case "d":
      numericDate = Math.round(value * day);
      break;
    case "week":
    case "weeks":
    case "w":
      numericDate = Math.round(value * week);
      break;
    default:
      numericDate = Math.round(value * year);
      break;
  }
  if (matched[1] === "-" || matched[4] === "ago") {
    return -numericDate;
  }
  return numericDate;
}, "default");

// ../node_modules/jose/dist/webapi/lib/jwt_claims_set.js
function validateInput(label, input) {
  if (!Number.isFinite(input)) {
    throw new TypeError(`Invalid ${label} input`);
  }
  return input;
}
__name(validateInput, "validateInput");
var normalizeTyp = /* @__PURE__ */ __name((value) => {
  if (value.includes("/")) {
    return value.toLowerCase();
  }
  return `application/${value.toLowerCase()}`;
}, "normalizeTyp");
var checkAudiencePresence = /* @__PURE__ */ __name((audPayload, audOption) => {
  if (typeof audPayload === "string") {
    return audOption.includes(audPayload);
  }
  if (Array.isArray(audPayload)) {
    return audOption.some(Set.prototype.has.bind(new Set(audPayload)));
  }
  return false;
}, "checkAudiencePresence");
function validateClaimsSet(protectedHeader, encodedPayload, options = {}) {
  let payload;
  try {
    payload = JSON.parse(decoder.decode(encodedPayload));
  } catch {
  }
  if (!is_object_default(payload)) {
    throw new JWTInvalid("JWT Claims Set must be a top-level JSON object");
  }
  const { typ } = options;
  if (typ && (typeof protectedHeader.typ !== "string" || normalizeTyp(protectedHeader.typ) !== normalizeTyp(typ))) {
    throw new JWTClaimValidationFailed('unexpected "typ" JWT header value', payload, "typ", "check_failed");
  }
  const { requiredClaims = [], issuer, subject: subject2, audience, maxTokenAge } = options;
  const presenceCheck = [...requiredClaims];
  if (maxTokenAge !== void 0)
    presenceCheck.push("iat");
  if (audience !== void 0)
    presenceCheck.push("aud");
  if (subject2 !== void 0)
    presenceCheck.push("sub");
  if (issuer !== void 0)
    presenceCheck.push("iss");
  for (const claim2 of new Set(presenceCheck.reverse())) {
    if (!(claim2 in payload)) {
      throw new JWTClaimValidationFailed(`missing required "${claim2}" claim`, payload, claim2, "missing");
    }
  }
  if (issuer && !(Array.isArray(issuer) ? issuer : [issuer]).includes(payload.iss)) {
    throw new JWTClaimValidationFailed('unexpected "iss" claim value', payload, "iss", "check_failed");
  }
  if (subject2 && payload.sub !== subject2) {
    throw new JWTClaimValidationFailed('unexpected "sub" claim value', payload, "sub", "check_failed");
  }
  if (audience && !checkAudiencePresence(payload.aud, typeof audience === "string" ? [audience] : audience)) {
    throw new JWTClaimValidationFailed('unexpected "aud" claim value', payload, "aud", "check_failed");
  }
  let tolerance;
  switch (typeof options.clockTolerance) {
    case "string":
      tolerance = secs_default(options.clockTolerance);
      break;
    case "number":
      tolerance = options.clockTolerance;
      break;
    case "undefined":
      tolerance = 0;
      break;
    default:
      throw new TypeError("Invalid clockTolerance option type");
  }
  const { currentDate } = options;
  const now2 = epoch_default(currentDate || /* @__PURE__ */ new Date());
  if ((payload.iat !== void 0 || maxTokenAge) && typeof payload.iat !== "number") {
    throw new JWTClaimValidationFailed('"iat" claim must be a number', payload, "iat", "invalid");
  }
  if (payload.nbf !== void 0) {
    if (typeof payload.nbf !== "number") {
      throw new JWTClaimValidationFailed('"nbf" claim must be a number', payload, "nbf", "invalid");
    }
    if (payload.nbf > now2 + tolerance) {
      throw new JWTClaimValidationFailed('"nbf" claim timestamp check failed', payload, "nbf", "check_failed");
    }
  }
  if (payload.exp !== void 0) {
    if (typeof payload.exp !== "number") {
      throw new JWTClaimValidationFailed('"exp" claim must be a number', payload, "exp", "invalid");
    }
    if (payload.exp <= now2 - tolerance) {
      throw new JWTExpired('"exp" claim timestamp check failed', payload, "exp", "check_failed");
    }
  }
  if (maxTokenAge) {
    const age2 = now2 - payload.iat;
    const max = typeof maxTokenAge === "number" ? maxTokenAge : secs_default(maxTokenAge);
    if (age2 - tolerance > max) {
      throw new JWTExpired('"iat" claim timestamp check failed (too far in the past)', payload, "iat", "check_failed");
    }
    if (age2 < 0 - tolerance) {
      throw new JWTClaimValidationFailed('"iat" claim timestamp check failed (it should be in the past)', payload, "iat", "check_failed");
    }
  }
  return payload;
}
__name(validateClaimsSet, "validateClaimsSet");
var JWTClaimsBuilder = class {
  static {
    __name(this, "JWTClaimsBuilder");
  }
  #payload;
  constructor(payload) {
    if (!is_object_default(payload)) {
      throw new TypeError("JWT Claims Set MUST be an object");
    }
    this.#payload = structuredClone(payload);
  }
  data() {
    return encoder.encode(JSON.stringify(this.#payload));
  }
  get iss() {
    return this.#payload.iss;
  }
  set iss(value) {
    this.#payload.iss = value;
  }
  get sub() {
    return this.#payload.sub;
  }
  set sub(value) {
    this.#payload.sub = value;
  }
  get aud() {
    return this.#payload.aud;
  }
  set aud(value) {
    this.#payload.aud = value;
  }
  set jti(value) {
    this.#payload.jti = value;
  }
  set nbf(value) {
    if (typeof value === "number") {
      this.#payload.nbf = validateInput("setNotBefore", value);
    } else if (value instanceof Date) {
      this.#payload.nbf = validateInput("setNotBefore", epoch_default(value));
    } else {
      this.#payload.nbf = epoch_default(/* @__PURE__ */ new Date()) + secs_default(value);
    }
  }
  set exp(value) {
    if (typeof value === "number") {
      this.#payload.exp = validateInput("setExpirationTime", value);
    } else if (value instanceof Date) {
      this.#payload.exp = validateInput("setExpirationTime", epoch_default(value));
    } else {
      this.#payload.exp = epoch_default(/* @__PURE__ */ new Date()) + secs_default(value);
    }
  }
  set iat(value) {
    if (typeof value === "undefined") {
      this.#payload.iat = epoch_default(/* @__PURE__ */ new Date());
    } else if (value instanceof Date) {
      this.#payload.iat = validateInput("setIssuedAt", epoch_default(value));
    } else if (typeof value === "string") {
      this.#payload.iat = validateInput("setIssuedAt", epoch_default(/* @__PURE__ */ new Date()) + secs_default(value));
    } else {
      this.#payload.iat = validateInput("setIssuedAt", value);
    }
  }
};

// ../node_modules/jose/dist/webapi/jwt/verify.js
async function jwtVerify(jwt, key, options) {
  const verified = await compactVerify(jwt, key, options);
  if (verified.protectedHeader.crit?.includes("b64") && verified.protectedHeader.b64 === false) {
    throw new JWTInvalid("JWTs MUST NOT use unencoded payload");
  }
  const payload = validateClaimsSet(verified.protectedHeader, verified.payload, options);
  const result = { payload, protectedHeader: verified.protectedHeader };
  if (typeof key === "function") {
    return { ...result, key: verified.key };
  }
  return result;
}
__name(jwtVerify, "jwtVerify");

// ../node_modules/jose/dist/webapi/lib/sign.js
var sign_default = /* @__PURE__ */ __name(async (alg, key, data) => {
  const cryptoKey = await get_sign_verify_key_default(alg, key, "sign");
  check_key_length_default(alg, cryptoKey);
  const signature = await crypto.subtle.sign(subtle_dsa_default(alg, cryptoKey.algorithm), cryptoKey, data);
  return new Uint8Array(signature);
}, "default");

// ../node_modules/jose/dist/webapi/jws/flattened/sign.js
var FlattenedSign = class {
  static {
    __name(this, "FlattenedSign");
  }
  #payload;
  #protectedHeader;
  #unprotectedHeader;
  constructor(payload) {
    if (!(payload instanceof Uint8Array)) {
      throw new TypeError("payload must be an instance of Uint8Array");
    }
    this.#payload = payload;
  }
  setProtectedHeader(protectedHeader) {
    if (this.#protectedHeader) {
      throw new TypeError("setProtectedHeader can only be called once");
    }
    this.#protectedHeader = protectedHeader;
    return this;
  }
  setUnprotectedHeader(unprotectedHeader) {
    if (this.#unprotectedHeader) {
      throw new TypeError("setUnprotectedHeader can only be called once");
    }
    this.#unprotectedHeader = unprotectedHeader;
    return this;
  }
  async sign(key, options) {
    if (!this.#protectedHeader && !this.#unprotectedHeader) {
      throw new JWSInvalid("either setProtectedHeader or setUnprotectedHeader must be called before #sign()");
    }
    if (!is_disjoint_default(this.#protectedHeader, this.#unprotectedHeader)) {
      throw new JWSInvalid("JWS Protected and JWS Unprotected Header Parameter names must be disjoint");
    }
    const joseHeader = {
      ...this.#protectedHeader,
      ...this.#unprotectedHeader
    };
    const extensions = validate_crit_default(JWSInvalid, /* @__PURE__ */ new Map([["b64", true]]), options?.crit, this.#protectedHeader, joseHeader);
    let b642 = true;
    if (extensions.has("b64")) {
      b642 = this.#protectedHeader.b64;
      if (typeof b642 !== "boolean") {
        throw new JWSInvalid('The "b64" (base64url-encode payload) Header Parameter must be a boolean');
      }
    }
    const { alg } = joseHeader;
    if (typeof alg !== "string" || !alg) {
      throw new JWSInvalid('JWS "alg" (Algorithm) Header Parameter missing or invalid');
    }
    check_key_type_default(alg, key, "sign");
    let payload = this.#payload;
    if (b642) {
      payload = encoder.encode(encode(payload));
    }
    let protectedHeader;
    if (this.#protectedHeader) {
      protectedHeader = encoder.encode(encode(JSON.stringify(this.#protectedHeader)));
    } else {
      protectedHeader = encoder.encode("");
    }
    const data = concat(protectedHeader, encoder.encode("."), payload);
    const k = await normalize_key_default(key, alg);
    const signature = await sign_default(alg, k, data);
    const jws = {
      signature: encode(signature),
      payload: ""
    };
    if (b642) {
      jws.payload = decoder.decode(payload);
    }
    if (this.#unprotectedHeader) {
      jws.header = this.#unprotectedHeader;
    }
    if (this.#protectedHeader) {
      jws.protected = decoder.decode(protectedHeader);
    }
    return jws;
  }
};

// ../node_modules/jose/dist/webapi/jws/compact/sign.js
var CompactSign = class {
  static {
    __name(this, "CompactSign");
  }
  #flattened;
  constructor(payload) {
    this.#flattened = new FlattenedSign(payload);
  }
  setProtectedHeader(protectedHeader) {
    this.#flattened.setProtectedHeader(protectedHeader);
    return this;
  }
  async sign(key, options) {
    const jws = await this.#flattened.sign(key, options);
    if (jws.payload === void 0) {
      throw new TypeError("use the flattened module for creating JWS with b64: false");
    }
    return `${jws.protected}.${jws.payload}.${jws.signature}`;
  }
};

// ../node_modules/jose/dist/webapi/jwt/sign.js
var SignJWT = class {
  static {
    __name(this, "SignJWT");
  }
  #protectedHeader;
  #jwt;
  constructor(payload = {}) {
    this.#jwt = new JWTClaimsBuilder(payload);
  }
  setIssuer(issuer) {
    this.#jwt.iss = issuer;
    return this;
  }
  setSubject(subject2) {
    this.#jwt.sub = subject2;
    return this;
  }
  setAudience(audience) {
    this.#jwt.aud = audience;
    return this;
  }
  setJti(jwtId) {
    this.#jwt.jti = jwtId;
    return this;
  }
  setNotBefore(input) {
    this.#jwt.nbf = input;
    return this;
  }
  setExpirationTime(input) {
    this.#jwt.exp = input;
    return this;
  }
  setIssuedAt(input) {
    this.#jwt.iat = input;
    return this;
  }
  setProtectedHeader(protectedHeader) {
    this.#protectedHeader = protectedHeader;
    return this;
  }
  async sign(key, options) {
    const sig = new CompactSign(this.#jwt.data());
    sig.setProtectedHeader(this.#protectedHeader);
    if (Array.isArray(this.#protectedHeader?.crit) && this.#protectedHeader.crit.includes("b64") && this.#protectedHeader.b64 === false) {
      throw new JWTInvalid("JWTs MUST NOT use unencoded payload");
    }
    return sig.sign(key, options);
  }
};

// ../node_modules/jose/dist/webapi/jwks/local.js
function getKtyFromAlg(alg) {
  switch (typeof alg === "string" && alg.slice(0, 2)) {
    case "RS":
    case "PS":
      return "RSA";
    case "ES":
      return "EC";
    case "Ed":
      return "OKP";
    case "ML":
      return "AKP";
    default:
      throw new JOSENotSupported('Unsupported "alg" value for a JSON Web Key Set');
  }
}
__name(getKtyFromAlg, "getKtyFromAlg");
function isJWKSLike(jwks) {
  return jwks && typeof jwks === "object" && Array.isArray(jwks.keys) && jwks.keys.every(isJWKLike);
}
__name(isJWKSLike, "isJWKSLike");
function isJWKLike(key) {
  return is_object_default(key);
}
__name(isJWKLike, "isJWKLike");
var LocalJWKSet = class {
  static {
    __name(this, "LocalJWKSet");
  }
  #jwks;
  #cached = /* @__PURE__ */ new WeakMap();
  constructor(jwks) {
    if (!isJWKSLike(jwks)) {
      throw new JWKSInvalid("JSON Web Key Set malformed");
    }
    this.#jwks = structuredClone(jwks);
  }
  jwks() {
    return this.#jwks;
  }
  async getKey(protectedHeader, token) {
    const { alg, kid } = { ...protectedHeader, ...token?.header };
    const kty = getKtyFromAlg(alg);
    const candidates = this.#jwks.keys.filter((jwk2) => {
      let candidate = kty === jwk2.kty;
      if (candidate && typeof kid === "string") {
        candidate = kid === jwk2.kid;
      }
      if (candidate && (typeof jwk2.alg === "string" || kty === "AKP")) {
        candidate = alg === jwk2.alg;
      }
      if (candidate && typeof jwk2.use === "string") {
        candidate = jwk2.use === "sig";
      }
      if (candidate && Array.isArray(jwk2.key_ops)) {
        candidate = jwk2.key_ops.includes("verify");
      }
      if (candidate) {
        switch (alg) {
          case "ES256":
            candidate = jwk2.crv === "P-256";
            break;
          case "ES384":
            candidate = jwk2.crv === "P-384";
            break;
          case "ES512":
            candidate = jwk2.crv === "P-521";
            break;
          case "Ed25519":
          case "EdDSA":
            candidate = jwk2.crv === "Ed25519";
            break;
        }
      }
      return candidate;
    });
    const { 0: jwk, length } = candidates;
    if (length === 0) {
      throw new JWKSNoMatchingKey();
    }
    if (length !== 1) {
      const error = new JWKSMultipleMatchingKeys();
      const _cached = this.#cached;
      error[Symbol.asyncIterator] = async function* () {
        for (const jwk2 of candidates) {
          try {
            yield await importWithAlgCache(_cached, jwk2, alg);
          } catch {
          }
        }
      };
      throw error;
    }
    return importWithAlgCache(this.#cached, jwk, alg);
  }
};
async function importWithAlgCache(cache2, jwk, alg) {
  const cached = cache2.get(jwk) || cache2.set(jwk, {}).get(jwk);
  if (cached[alg] === void 0) {
    const key = await importJWK({ ...jwk, ext: true }, alg);
    if (key instanceof Uint8Array || key.type !== "public") {
      throw new JWKSInvalid("JSON Web Key Set members must be public keys");
    }
    cached[alg] = key;
  }
  return cached[alg];
}
__name(importWithAlgCache, "importWithAlgCache");
function createLocalJWKSet(jwks) {
  const set = new LocalJWKSet(jwks);
  const localJWKSet = /* @__PURE__ */ __name(async (protectedHeader, token) => set.getKey(protectedHeader, token), "localJWKSet");
  Object.defineProperties(localJWKSet, {
    jwks: {
      value: /* @__PURE__ */ __name(() => structuredClone(set.jwks()), "value"),
      enumerable: false,
      configurable: false,
      writable: false
    }
  });
  return localJWKSet;
}
__name(createLocalJWKSet, "createLocalJWKSet");

// ../node_modules/jose/dist/webapi/jwks/remote.js
function isCloudflareWorkers() {
  return typeof WebSocketPair !== "undefined" || typeof navigator !== "undefined" && true || typeof EdgeRuntime !== "undefined" && EdgeRuntime === "vercel";
}
__name(isCloudflareWorkers, "isCloudflareWorkers");
var USER_AGENT;
if (typeof navigator === "undefined" || !"Cloudflare-Workers"?.startsWith?.("Mozilla/5.0 ")) {
  const NAME = "jose";
  const VERSION = "v6.1.0";
  USER_AGENT = `${NAME}/${VERSION}`;
}
var customFetch = /* @__PURE__ */ Symbol();
async function fetchJwks(url, headers, signal, fetchImpl = fetch) {
  const response = await fetchImpl(url, {
    method: "GET",
    signal,
    redirect: "manual",
    headers
  }).catch((err) => {
    if (err.name === "TimeoutError") {
      throw new JWKSTimeout();
    }
    throw err;
  });
  if (response.status !== 200) {
    throw new JOSEError("Expected 200 OK from the JSON Web Key Set HTTP response");
  }
  try {
    return await response.json();
  } catch {
    throw new JOSEError("Failed to parse the JSON Web Key Set HTTP response as JSON");
  }
}
__name(fetchJwks, "fetchJwks");
var jwksCache = /* @__PURE__ */ Symbol();
function isFreshJwksCache(input, cacheMaxAge) {
  if (typeof input !== "object" || input === null) {
    return false;
  }
  if (!("uat" in input) || typeof input.uat !== "number" || Date.now() - input.uat >= cacheMaxAge) {
    return false;
  }
  if (!("jwks" in input) || !is_object_default(input.jwks) || !Array.isArray(input.jwks.keys) || !Array.prototype.every.call(input.jwks.keys, is_object_default)) {
    return false;
  }
  return true;
}
__name(isFreshJwksCache, "isFreshJwksCache");
var RemoteJWKSet = class {
  static {
    __name(this, "RemoteJWKSet");
  }
  #url;
  #timeoutDuration;
  #cooldownDuration;
  #cacheMaxAge;
  #jwksTimestamp;
  #pendingFetch;
  #headers;
  #customFetch;
  #local;
  #cache;
  constructor(url, options) {
    if (!(url instanceof URL)) {
      throw new TypeError("url must be an instance of URL");
    }
    this.#url = new URL(url.href);
    this.#timeoutDuration = typeof options?.timeoutDuration === "number" ? options?.timeoutDuration : 5e3;
    this.#cooldownDuration = typeof options?.cooldownDuration === "number" ? options?.cooldownDuration : 3e4;
    this.#cacheMaxAge = typeof options?.cacheMaxAge === "number" ? options?.cacheMaxAge : 6e5;
    this.#headers = new Headers(options?.headers);
    if (USER_AGENT && !this.#headers.has("User-Agent")) {
      this.#headers.set("User-Agent", USER_AGENT);
    }
    if (!this.#headers.has("accept")) {
      this.#headers.set("accept", "application/json");
      this.#headers.append("accept", "application/jwk-set+json");
    }
    this.#customFetch = options?.[customFetch];
    if (options?.[jwksCache] !== void 0) {
      this.#cache = options?.[jwksCache];
      if (isFreshJwksCache(options?.[jwksCache], this.#cacheMaxAge)) {
        this.#jwksTimestamp = this.#cache.uat;
        this.#local = createLocalJWKSet(this.#cache.jwks);
      }
    }
  }
  pendingFetch() {
    return !!this.#pendingFetch;
  }
  coolingDown() {
    return typeof this.#jwksTimestamp === "number" ? Date.now() < this.#jwksTimestamp + this.#cooldownDuration : false;
  }
  fresh() {
    return typeof this.#jwksTimestamp === "number" ? Date.now() < this.#jwksTimestamp + this.#cacheMaxAge : false;
  }
  jwks() {
    return this.#local?.jwks();
  }
  async getKey(protectedHeader, token) {
    if (!this.#local || !this.fresh()) {
      await this.reload();
    }
    try {
      return await this.#local(protectedHeader, token);
    } catch (err) {
      if (err instanceof JWKSNoMatchingKey) {
        if (this.coolingDown() === false) {
          await this.reload();
          return this.#local(protectedHeader, token);
        }
      }
      throw err;
    }
  }
  async reload() {
    if (this.#pendingFetch && isCloudflareWorkers()) {
      this.#pendingFetch = void 0;
    }
    this.#pendingFetch ||= fetchJwks(this.#url.href, this.#headers, AbortSignal.timeout(this.#timeoutDuration), this.#customFetch).then((json2) => {
      this.#local = createLocalJWKSet(json2);
      if (this.#cache) {
        this.#cache.uat = Date.now();
        this.#cache.jwks = json2;
      }
      this.#jwksTimestamp = Date.now();
      this.#pendingFetch = void 0;
    }).catch((err) => {
      this.#pendingFetch = void 0;
      throw err;
    });
    await this.#pendingFetch;
  }
};
function createRemoteJWKSet(url, options) {
  const set = new RemoteJWKSet(url, options);
  const remoteJWKSet = /* @__PURE__ */ __name(async (protectedHeader, token) => set.getKey(protectedHeader, token), "remoteJWKSet");
  Object.defineProperties(remoteJWKSet, {
    coolingDown: {
      get: /* @__PURE__ */ __name(() => set.coolingDown(), "get"),
      enumerable: true,
      configurable: false
    },
    fresh: {
      get: /* @__PURE__ */ __name(() => set.fresh(), "get"),
      enumerable: true,
      configurable: false
    },
    reload: {
      value: /* @__PURE__ */ __name(() => set.reload(), "value"),
      enumerable: true,
      configurable: false,
      writable: false
    },
    reloading: {
      get: /* @__PURE__ */ __name(() => set.pendingFetch(), "get"),
      enumerable: true,
      configurable: false
    },
    jwks: {
      value: /* @__PURE__ */ __name(() => set.jwks(), "value"),
      enumerable: true,
      configurable: false,
      writable: false
    }
  });
  return remoteJWKSet;
}
__name(createRemoteJWKSet, "createRemoteJWKSet");

// src/http.ts
var ApiError = class extends Error {
  constructor(code, message2, extra = {}) {
    super(message2);
    this.code = code;
    this.extra = extra;
  }
  code;
  extra;
  static {
    __name(this, "ApiError");
  }
  get status() {
    return P.errors[this.code];
  }
};
var fail = /* @__PURE__ */ __name((code, message2, extra = {}) => {
  throw new ApiError(code, message2, extra);
}, "fail");
function json(v, status2 = 200, headers = {}) {
  return new Response(JSON.stringify(v), { status: status2, headers: { "Content-Type": "application/json", ...headers } });
}
__name(json, "json");
function errorResponse(e) {
  const body2 = { error: { code: e.code, message: e.message, ...e.extra } };
  const headers = e.extra.retry_after ? { "Retry-After": String(e.extra.retry_after) } : {};
  return json(body2, e.status, headers);
}
__name(errorResponse, "errorResponse");
async function body(req) {
  try {
    return await req.json();
  } catch {
    return fail("bad_request", "the body isn't JSON");
  }
}
__name(body, "body");
var now = /* @__PURE__ */ __name(() => Date.now(), "now");
async function sha256hex(s) {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s)));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}
__name(sha256hex, "sha256hex");
function newId(prefix) {
  const b = crypto.getRandomValues(new Uint8Array(16));
  const a = "abcdefghijklmnopqrstuvwxyz234567";
  let bits = 0, v = 0, out = "";
  for (const x of b) {
    v = v << 8 | x;
    bits += 8;
    while (bits >= 5) {
      out += a[v >>> bits - 5 & 31];
      bits -= 5;
    }
  }
  if (bits) out += a[v << 5 - bits & 31];
  return prefix + out;
}
__name(newId, "newId");

// src/apple.ts
var ISSUER = "https://appleid.apple.com";
var keys = createRemoteJWKSet(new URL(`${ISSUER}/auth/keys`));
var send = /* @__PURE__ */ __name((input, init) => fetch(input, init), "send");
var RELAY = /@privaterelay\.appleid\.com$/i;
async function verify(env, b) {
  if (typeof b.identity_token !== "string" || typeof b.nonce !== "string" || !b.nonce) fail("bad_request", "identity_token and nonce");
  const audience = (env.APPLE_CLIENT_IDS ?? "").split(",").map((s) => s.trim()).filter(Boolean);
  if (!audience.length) fail("unavailable", "Sign in with Apple isn't set up");
  try {
    const { payload: p } = await jwtVerify(b.identity_token, keys, { issuer: ISSUER, audience });
    if (typeof p.sub !== "string" || !p.sub) fail("unauthorized", "the Apple sign-in has no subject");
    if (p.nonce !== await sha256hex(b.nonce)) fail("unauthorized", "the Apple sign-in doesn't match this request");
    const verified = p.email_verified === true || p.email_verified === "true";
    const email = typeof p.email === "string" ? p.email.trim() : "";
    return { subject: p.sub, email, verified, client: typeof p.aud === "string" ? p.aud : audience.find((a) => p.aud.includes(a)) };
  } catch (e) {
    if (e instanceof ApiError) throw e;
    return fail("unauthorized", "the Apple sign-in couldn't be verified");
  }
}
__name(verify, "verify");
function pem(p8) {
  let s = p8.trim();
  if (/^([0-9a-f]{2})+$/i.test(s)) s = new TextDecoder().decode(Uint8Array.from(s.match(/../g), (h) => parseInt(h, 16))).trim();
  s = s.replace(/\\n/g, "\n");
  return s.includes("-----BEGIN") ? s : `-----BEGIN PRIVATE KEY-----
${s}
-----END PRIVATE KEY-----`;
}
__name(pem, "pem");
async function clientSecret(env, client) {
  if (!env.APPLE_P8 || !env.APPLE_KEY_ID || !env.APPLE_TEAM_ID) return null;
  const key = await importPKCS8(pem(env.APPLE_P8), "ES256");
  const t = Math.floor(Date.now() / 1e3);
  return new SignJWT({}).setProtectedHeader({ alg: "ES256", kid: env.APPLE_KEY_ID }).setIssuer(env.APPLE_TEAM_ID).setIssuedAt(t).setExpirationTime(t + 300).setAudience(ISSUER).setSubject(client).sign(key);
}
__name(clientSecret, "clientSecret");
async function sealKey(env) {
  const base = await crypto.subtle.importKey("raw", new TextEncoder().encode(pem(env.APPLE_P8)), "HKDF", false, ["deriveKey"]);
  return crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt: new TextEncoder().encode("quiet apple refresh token"), info: new Uint8Array() }, base, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}
__name(sealKey, "sealKey");
var b64 = /* @__PURE__ */ __name((u) => btoa(String.fromCharCode(...u)), "b64");
var unb64 = /* @__PURE__ */ __name((s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0)), "unb64");
async function seal(env, text3) {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv }, await sealKey(env), new TextEncoder().encode(text3)));
  return `v1.${b64(iv)}.${b64(ct)}`;
}
__name(seal, "seal");
async function unseal(env, sealed) {
  const [v, iv, ct] = sealed.split(".");
  if (v !== "v1" || !iv || !ct) return null;
  try {
    return new TextDecoder().decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv: unb64(iv) }, await sealKey(env), unb64(ct)));
  } catch {
    return null;
  }
}
__name(unseal, "unseal");
async function keep(env, user, id, code) {
  if (typeof code !== "string" || !code) return;
  try {
    const secret2 = await clientSecret(env, id.client);
    if (!secret2) {
      console.log("apple: no .p8 key, the authorization code isn't traded (revoking on deletion will be skipped)");
      return;
    }
    const r = await send(`${ISSUER}/auth/token`, { method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ client_id: id.client, client_secret: secret2, code, grant_type: "authorization_code" }) });
    const j = await r.json().catch(() => ({}));
    if (!r.ok || !j.refresh_token) {
      console.log(`apple: trading the code failed: ${r.status} ${j.error ?? ""}`);
      return;
    }
    await env.DB.prepare("INSERT INTO apple_tokens (subject, user_id, client_id, refresh_sealed, created_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(subject) DO UPDATE SET user_id = excluded.user_id, client_id = excluded.client_id, refresh_sealed = excluded.refresh_sealed, created_at = excluded.created_at").bind(id.subject, user, id.client, await seal(env, j.refresh_token), Date.now()).run();
  } catch (e) {
    console.log(`apple: trading the code failed: ${e instanceof Error ? e.message : e}`);
  }
}
__name(keep, "keep");
async function revoke(env, user) {
  const rows = (await env.DB.prepare("SELECT subject, client_id, refresh_sealed FROM apple_tokens WHERE user_id = ?").bind(user).all()).results;
  for (const row of rows) {
    try {
      const secret2 = await clientSecret(env, row.client_id);
      const token = secret2 ? await unseal(env, row.refresh_sealed) : null;
      if (!secret2 || !token) {
        console.log(`apple: revoking skipped for an account being deleted (${secret2 ? "token unreadable" : "no .p8 key"})`);
        continue;
      }
      const r = await send(`${ISSUER}/auth/revoke`, { method: "POST", headers: { "Content-Type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ client_id: row.client_id, client_secret: secret2, token, token_type_hint: "refresh_token" }) });
      if (!r.ok) console.log(`apple: revoking failed: ${r.status}`);
    } catch (e) {
      console.log(`apple: revoking failed: ${e instanceof Error ? e.message : e}`);
    }
  }
  await env.DB.prepare("DELETE FROM apple_tokens WHERE user_id = ?").bind(user).run();
}
__name(revoke, "revoke");

// src/limiter.ts
import { DurableObject } from "cloudflare:workers";
var Limiter = class extends DurableObject {
  static {
    __name(this, "Limiter");
  }
  /** False when the address has spent its attempts for now. */
  async take(capacity, periodMs) {
    const t = Date.now();
    const b = await this.ctx.storage.get("b") ?? [capacity, t];
    const tokens = Math.min(capacity, b[0] + (t - b[1]) / periodMs * capacity);
    const ok = tokens >= 1;
    await this.ctx.storage.put("b", [ok ? tokens - 1 : tokens, t]);
    await this.ctx.storage.setAlarm(t + 2 * periodMs);
    return ok;
  }
  async alarm() {
    await this.ctx.storage.deleteAll();
  }
};
var clientIp = /* @__PURE__ */ __name((req) => req.headers.get("CF-Connecting-IP"), "clientIp");
var ipHash = /* @__PURE__ */ __name(async (ip) => (await sha256hex(`quiet-ip:${ip}`)).slice(0, 32), "ipHash");
async function take(env, name, capacity, periodMs) {
  return env.LIMITER.get(env.LIMITER.idFromName(name)).take(capacity, periodMs);
}
__name(take, "take");
async function limitSignIn(env, ip) {
  if (!ip) return;
  if (!await take(env, `sign-in:${await ipHash(ip)}`, P.auth_per_ip_per_minute, 6e4)) fail("rate_limited", "too many sign-ins from this network; try again in a minute", { retry_after: 60 });
}
__name(limitSignIn, "limitSignIn");

// src/email.ts
var CODE_TTL = 10 * 6e4;
var MAX_TRIES = 5;
var RESEND_AFTER = 6e4;
var PER_EMAIL_PER_HOUR = 5;
var PER_IP_PER_HOUR = 10;
var HOUR = 36e5;
function normalize(email) {
  const e = typeof email === "string" ? email.trim().toLowerCase() : "";
  if (e.length > 254 || !/^[^@\s"<>,;:()\[\]\\]{1,64}@[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$/.test(e)) fail("bad_request", "that doesn't look like an email address");
  return e;
}
__name(normalize, "normalize");
function secret(env) {
  const s = env.EMAIL_CODE_SECRET ?? (env.ENVIRONMENT === "dev" ? "quiet-dev-email-code" : "");
  if (s.length < 16 || !env.EMAIL || !env.EMAIL_FROM) fail("unavailable", "signing in with email isn't set up");
  return s;
}
__name(secret, "secret");
async function hmac(key, email, code) {
  const k = await crypto.subtle.importKey("raw", new TextEncoder().encode(key), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const d = new Uint8Array(await crypto.subtle.sign("HMAC", k, new TextEncoder().encode(`quiet-email-code
${email}
${code}`)));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}
__name(hmac, "hmac");
function newCode() {
  const a = new Uint32Array(1);
  do
    crypto.getRandomValues(a);
  while (a[0] >= 4294e6);
  return String(a[0] % 1e6).padStart(6, "0");
}
__name(newCode, "newCode");
async function start(env, email, ip) {
  const key = secret(env);
  const t = now();
  const last = await env.DB.prepare("SELECT created_at FROM email_codes WHERE email = ?").bind(email).first();
  if (last && t - last.created_at < RESEND_AFTER) {
    const wait = Math.ceil((RESEND_AFTER - (t - last.created_at)) / 1e3);
    fail("rate_limited", "a code was sent just now; wait a moment before asking for another", { retry_after: wait });
  }
  if (ip && !await take(env, `email-ip:${await ipHash(ip)}`, PER_IP_PER_HOUR, HOUR)) fail("rate_limited", "too many codes from this network; try again later", { retry_after: 600 });
  if (!await take(env, `email:${await ipHash(email)}`, PER_EMAIL_PER_HOUR, HOUR)) fail("rate_limited", "too many codes for this address; try again later", { retry_after: 600 });
  const code = newCode();
  await env.DB.prepare("INSERT INTO email_codes (email, code_hash, tries, created_at, expires_at) VALUES (?, ?, 0, ?, ?) ON CONFLICT (email) DO UPDATE SET code_hash = excluded.code_hash, tries = 0, created_at = excluded.created_at, expires_at = excluded.expires_at").bind(email, await hmac(key, email, code), t, t + CODE_TTL).run();
  try {
    await env.EMAIL.send({ to: email, from: { email: env.EMAIL_FROM, name: "Quiet" }, subject: subject(code), text: text(code), html: html(code) });
  } catch (e) {
    console.error("email: sending failed", e.code ?? "", String(e));
    await env.DB.prepare("DELETE FROM email_codes WHERE email = ? AND created_at = ?").bind(email, t).run();
    fail("unavailable", "the email couldn't be sent; try again in a moment");
  }
  return { sent: true, resend_after: RESEND_AFTER / 1e3, expires_in: CODE_TTL / 1e3 };
}
__name(start, "start");
async function check(env, email, code) {
  const key = secret(env);
  const c = typeof code === "string" ? code.normalize("NFKC").replace(/[\s-]+/g, "") : "";
  const t = now();
  const row = await env.DB.prepare("UPDATE email_codes SET tries = tries + 1 WHERE email = ? AND tries < ? AND expires_at > ? RETURNING code_hash, tries").bind(email, MAX_TRIES, t).first();
  if (!row) {
    await env.DB.prepare("DELETE FROM email_codes WHERE email = ? AND (expires_at <= ? OR tries >= ?)").bind(email, t, MAX_TRIES).run();
    fail("unauthorized", EMAIL_CODE_EXPIRED);
  }
  const given = /^\d{6}$/.test(c) ? await hmac(key, email, c) : "";
  const enc3 = new TextEncoder();
  const right = given.length === row.code_hash.length && crypto.subtle.timingSafeEqual(enc3.encode(given), enc3.encode(row.code_hash));
  if (right) {
    const used = await env.DB.prepare("DELETE FROM email_codes WHERE email = ? AND code_hash = ? RETURNING email").bind(email, row.code_hash).first();
    if (used) return;
    fail("unauthorized", EMAIL_CODE_EXPIRED);
  }
  if (row.tries >= MAX_TRIES) {
    await env.DB.prepare("DELETE FROM email_codes WHERE email = ? AND code_hash = ?").bind(email, row.code_hash).run();
    fail("unauthorized", EMAIL_CODE_EXPIRED);
  }
  fail("unauthorized", EMAIL_CODE_WRONG);
}
__name(check, "check");
var subject = /* @__PURE__ */ __name((code) => `${code} \u662F\u4F60\u7684 Quiet \u9A8C\u8BC1\u7801 \xB7 Your Quiet code`, "subject");
var text = /* @__PURE__ */ __name((code) => `\u4F60\u7684 Quiet \u767B\u5F55\u9A8C\u8BC1\u7801\uFF1A

    ${code}

10 \u5206\u949F\u5185\u6709\u6548\uFF0C\u53EA\u80FD\u7528\u4E00\u6B21\u3002\u5982\u679C\u4E0D\u662F\u4F60\u672C\u4EBA\u5728\u767B\u5F55\uFF0C\u5FFD\u7565\u8FD9\u5C01\u90AE\u4EF6\u5373\u53EF\u3002

Your Quiet sign-in code:

    ${code}

It works once, for 10 minutes. If you didn't try to sign in, you can ignore this email.

Quiet \xB7 https://quiet.md
`, "text");
var html = /* @__PURE__ */ __name((code) => `<!DOCTYPE html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="color-scheme" content="light dark"></head>
<body style="margin:0;padding:0;background:#ffffff">
<div style="max-width:480px;margin:0 auto;padding:40px 24px;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif;color:#1f2329;font-size:15px;line-height:1.6">
<p style="margin:0 0 4px">\u4F60\u7684 Quiet \u767B\u5F55\u9A8C\u8BC1\u7801</p>
<p style="margin:0 0 20px;color:#646a73">Your Quiet sign-in code</p>
<p style="margin:0 0 24px;font-size:32px;line-height:1.2;font-weight:600;letter-spacing:6px;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace">${code}</p>
<p style="margin:0 0 4px">10 \u5206\u949F\u5185\u6709\u6548\uFF0C\u53EA\u80FD\u7528\u4E00\u6B21\u3002\u5982\u679C\u4E0D\u662F\u4F60\u672C\u4EBA\u5728\u767B\u5F55\uFF0C\u5FFD\u7565\u8FD9\u5C01\u90AE\u4EF6\u5373\u53EF\u3002</p>
<p style="margin:0 0 32px;color:#646a73">It works once, for 10 minutes. If you didn't try to sign in, you can ignore this email.</p>
<p style="margin:0;font-size:13px;color:#8f959e"><a href="https://quiet.md" style="color:#8f959e">Quiet</a></p>
</div></body></html>`, "html");

// src/auth.ts
var CERTS = "https://www.googleapis.com/oauth2/v3/certs";
var googleKeys = createRemoteJWKSet(new URL(CERTS));
var send2 = /* @__PURE__ */ __name((input, init) => fetch(input, init), "send");
var DAY = 864e5;
var TEST_ENVIRONMENTS = /* @__PURE__ */ new Set(["staging", "dev"]);
var LIFETIME = { app: 365 * DAY, cli: 90 * DAY, web: 30 * DAY };
async function google(env, token, nonce) {
  if (env.DEV_AUTH === "1" && env.ENVIRONMENT === "dev" && token.startsWith("dev:")) {
    const email = token.slice(4);
    return { subject: `dev-${email}`, email, name: email.split("@")[0], picture: null };
  }
  const secret2 = env.TEST_AUTH_SECRET;
  if (secret2 && secret2.length >= 32 && TEST_ENVIRONMENTS.has(env.ENVIRONMENT) && token.startsWith("test:")) {
    const [, given, email] = token.split(":");
    if (email && /^[^@\s]+@[^@\s]+$/.test(email) && await sha256hex(given ?? "") === await sha256hex(secret2))
      return { subject: `test-${email}`, email, name: email.split("@")[0], picture: null, quota: Number(email.match(/^quota-(\d+)(?:\+[^@]*)?@/)?.[1] ?? NaN) || void 0 };
    return fail("unauthorized", "bad test sign-in");
  }
  const audience = env.GOOGLE_CLIENT_IDS.split(",").map((s) => s.trim()).filter(Boolean);
  if (!audience.length) fail("unavailable", "sign-in isn't set up");
  try {
    const { payload: p } = await jwtVerify(token, googleKeys, { issuer: ["https://accounts.google.com", "accounts.google.com"], audience });
    if (p.email_verified !== true || typeof p.email !== "string" || typeof p.sub !== "string") fail("unauthorized", "the Google account's email isn't verified");
    if (nonce !== void 0 && p.nonce !== nonce) fail("unauthorized", "the Google sign-in doesn't match this request");
    return { subject: p.sub, email: p.email, name: typeof p.name === "string" ? p.name : "", picture: typeof p.picture === "string" ? p.picture : null };
  } catch (e) {
    if (e instanceof ApiError) throw e;
    return fail("unauthorized", "the Google sign-in couldn't be verified");
  }
}
__name(google, "google");
var CLOSED_BETA = "Quiet sync is in a closed beta, and this Google account isn't on the list yet.";
async function invited(env, email) {
  const e = email.trim().toLowerCase(), domain = e.slice(e.lastIndexOf("@"));
  return !!await env.DB.prepare("SELECT 1 FROM allowlist WHERE entry IN (?, ?) LIMIT 1").bind(e, domain).first();
}
__name(invited, "invited");
async function signIn(env, req) {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body(req);
  if (typeof b.id_token === "string" && b.id_token) return signInWith(env, b, req.headers.get(P.headers.app) ?? "", void 0, ip);
  if (b.code === void 0) fail("bad_request", "id_token");
  const t = await tradeCode(env, b);
  return signInWith(env, { ...b, id_token: t.id_token }, req.headers.get(P.headers.app) ?? "", t.nonce, ip);
}
__name(signIn, "signIn");
async function tradeCode(env, b) {
  const { code, code_verifier, redirect_uri, nonce } = b;
  if (typeof code !== "string" || !code) return fail("bad_request", "code");
  if (code.startsWith("dev:") || code.startsWith("test:")) return { id_token: code, nonce: void 0 };
  if (typeof code_verifier !== "string" || typeof nonce !== "string" || !nonce || typeof redirect_uri !== "string") return fail("bad_request", "code");
  if (!/^http:\/\/127\.0\.0\.1:\d{1,5}$/.test(redirect_uri)) return fail("bad_request", "redirect_uri");
  if (!env.GOOGLE_DESKTOP_CLIENT_ID || !env.GOOGLE_DESKTOP_CLIENT_SECRET) return fail("bad_request", "code");
  let r;
  try {
    r = await send2("https://oauth2.googleapis.com/token", {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ code, client_id: env.GOOGLE_DESKTOP_CLIENT_ID, client_secret: env.GOOGLE_DESKTOP_CLIENT_SECRET, redirect_uri, grant_type: "authorization_code", code_verifier })
    });
  } catch {
    return fail("unavailable", "Google couldn't be reached");
  }
  const tok = await r.json().catch(() => ({}));
  if (!r.ok || typeof tok.id_token !== "string") return fail("unauthorized", `Google refused the sign-in: ${typeof tok.error === "string" ? tok.error : r.status}`);
  return { id_token: tok.id_token, nonce };
}
__name(tradeCode, "tradeCode");
async function signInWith(env, b, appVersion, nonce, ip = null) {
  return open(env, "google", { ...await google(env, b.id_token ?? "", nonce), join: true }, b, appVersion, ip);
}
__name(signInWith, "signInWith");
async function signInApple(env, req) {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body(req);
  return signInAppleWith(env, b, req.headers.get(P.headers.app) ?? "", ip);
}
__name(signInApple, "signInApple");
async function apple(env, b) {
  const secret2 = env.TEST_AUTH_SECRET;
  if (secret2 && secret2.length >= 32 && TEST_ENVIRONMENTS.has(env.ENVIRONMENT) && typeof b.identity_token === "string" && b.identity_token.startsWith("test:")) {
    const [, given, email] = b.identity_token.split(":");
    if (!email || !/^[^@\s]+@[^@\s]+$/.test(email) || await sha256hex(given ?? "") !== await sha256hex(secret2)) fail("unauthorized", "bad test sign-in");
    return { subject: `test-${email}`, email, verified: true, client: "test" };
  }
  return verify(env, b);
}
__name(apple, "apple");
async function signInAppleWith(env, b, appVersion, ip) {
  const id = await apple(env, b);
  const name = typeof b.name === "string" ? b.name.trim().slice(0, 200) : "";
  const signed = await open(env, "apple", { subject: id.subject, email: id.email, name: name || id.email.split("@")[0], picture: null, join: id.verified && !!id.email && !RELAY.test(id.email) }, b, appVersion, ip);
  await keep(env, signed.user.id, id, b.authorization_code);
  return signed;
}
__name(signInAppleWith, "signInAppleWith");
async function emailStart(env, req) {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body(req);
  return start(env, normalize(b?.email), ip);
}
__name(emailStart, "emailStart");
async function signInEmail(env, req) {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body(req);
  return signInEmailWith(env, b, req.headers.get(P.headers.app) ?? "", ip);
}
__name(signInEmail, "signInEmail");
async function signInEmailWith(env, b, appVersion, ip) {
  const e = normalize(b?.email);
  await check(env, e, b.code);
  return open(env, "email", { subject: e, email: e, name: e.split("@")[0], picture: null, join: true }, b, appVersion, ip);
}
__name(signInEmailWith, "signInEmailWith");
async function open(env, provider, id, b, appVersion, ip) {
  const t = now();
  let row = await env.DB.prepare("SELECT u.* FROM identities i JOIN users u ON u.id = i.user_id WHERE i.provider = ? AND i.subject = ?").bind(provider, id.subject).first();
  if (row?.deleted_at) fail("forbidden", "this account is being deleted");
  if (!row && id.join) {
    row = await env.DB.prepare("SELECT * FROM users u WHERE lower(u.email) = ? AND u.deleted_at IS NULL AND NOT EXISTS (SELECT 1 FROM identities i WHERE i.user_id = u.id AND i.provider = ?) ORDER BY u.created_at LIMIT 1").bind(id.email.toLowerCase(), provider).first();
    if (row) await env.DB.prepare("INSERT INTO identities (provider, subject, user_id, email, created_at) VALUES (?, ?, ?, ?, ?)").bind(provider, id.subject, row.id, id.email, t).run();
  }
  if (!row) {
    if (!id.email) fail("bad_request", "Apple didn't share an email: remove Quiet under Settings \u203A Apple Account \u203A Sign in with Apple, then sign in again");
    if (env.SIGNUP !== "open" && !await invited(env, id.email)) fail("closed_beta", CLOSED_BETA);
    const uid = newId("u_");
    const quota2 = id.quota ?? P.quota_bytes;
    if (quota2 !== P.quota_bytes) await env.ACCOUNT.get(env.ACCOUNT.idFromName(uid)).setQuota(quota2);
    await env.DB.batch([
      env.DB.prepare("INSERT INTO users (id, email, name, picture, quota_bytes, created_at) VALUES (?, ?, ?, ?, ?, ?)").bind(uid, id.email, id.name, id.picture, quota2, t),
      env.DB.prepare("INSERT INTO identities (provider, subject, user_id, email, created_at) VALUES (?, ?, ?, ?, ?)").bind(provider, id.subject, uid, id.email, t)
    ]);
    row = { id: uid, email: id.email, name: id.name, picture: id.picture, plan: "beta" };
  } else if (provider === "google" && (row.email !== id.email || row.name !== id.name || row.picture !== id.picture)) {
    await env.DB.prepare("UPDATE users SET email = ?, name = ?, picture = ? WHERE id = ?").bind(id.email, id.name, id.picture, row.id).run();
    row = { ...row, email: id.email, name: id.name, picture: id.picture };
  }
  return newSession(env, row, b, appVersion, ip, provider === "google" ? "" : ` ${provider}`);
}
__name(open, "open");
async function newSession(env, row, b, appVersion, ip, how) {
  const t = now();
  const kind = b.platform === "cli" ? "cli" : b.platform === "web" ? "web" : "app";
  const token = `qs_${newId("")}${newId("")}`;
  await env.DB.batch([
    env.DB.prepare("INSERT INTO sessions (token_hash, user_id, kind, device_id, device_name, platform, app_version, created_at, last_seen, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)").bind(await sha256hex(token), row.id, kind, String(b.device_id ?? ""), String(b.device_name ?? "").slice(0, 200), String(b.platform ?? ""), appVersion.slice(0, 100), t, t, t + LIFETIME[kind]),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, ip_hash, time) VALUES (?, 'sign_in', ?, ?, ?)").bind(row.id, `${kind}${how}`, ip ? await ipHash(ip) : null, t)
  ]);
  const user = { id: row.id, email: row.email, name: row.name, picture: row.picture, plan: row.plan ?? "beta" };
  return { token, user };
}
__name(newSession, "newSession");
var PROVIDERS = ["google", "apple", "email"];
async function signInsOf(env, user) {
  const rows = (await env.DB.prepare("SELECT provider, email FROM identities WHERE user_id = ? ORDER BY provider = 'google' DESC, created_at").bind(user).all()).results;
  return rows.filter((r) => PROVIDERS.includes(r.provider)).map((r) => ({ provider: r.provider, email: r.email ?? "" }));
}
__name(signInsOf, "signInsOf");
async function link(env, user, b, nonce) {
  if (!PROVIDERS.includes(b?.provider)) fail("bad_request", "provider");
  const provider = b.provider;
  let subject2, address, appleId = null;
  if (b.provider === "google") {
    if (typeof b.id_token === "string" && b.id_token) {
      ({ subject: subject2, email: address } = await google(env, b.id_token, nonce ?? (typeof b.nonce === "string" ? b.nonce : void 0)));
    } else {
      if (b.code === void 0) fail("bad_request", "id_token");
      const t2 = await tradeCode(env, b);
      ({ subject: subject2, email: address } = await google(env, t2.id_token, t2.nonce));
    }
  } else if (b.provider === "email") {
    subject2 = address = normalize(b.email);
    await check(env, address, b.code);
  } else {
    appleId = await apple(env, b);
    ({ subject: subject2, email: address } = appleId);
  }
  const t = now();
  const owner2 = await env.DB.prepare("SELECT user_id FROM identities WHERE provider = ? AND subject = ?").bind(provider, subject2).first();
  if (owner2?.user_id !== user) {
    const mine = await env.DB.prepare("SELECT 1 FROM identities WHERE user_id = ? AND provider = ?").bind(user, provider).first();
    if (mine) fail("forbidden", LINK_HAS_ONE);
    if (owner2) {
      const other = owner2.user_id;
      const used = await env.DB.prepare("SELECT 1 FROM libraries WHERE user_id = ? LIMIT 1").bind(other).first();
      const usage = await env.ACCOUNT.get(env.ACCOUNT.idFromName(other)).usage();
      if (used || usage.current > 0 || usage.history > 0)
        fail("forbidden", LINK_IN_USE);
      const have = "SELECT provider FROM identities WHERE user_id = ?";
      await env.DB.batch([
        env.DB.prepare(`UPDATE apple_tokens SET user_id = ? WHERE user_id = ? AND subject IN (SELECT subject FROM identities WHERE user_id = ? AND provider = 'apple') AND 'apple' NOT IN (${have})`).bind(user, other, other, user),
        env.DB.prepare(`UPDATE identities SET user_id = ? WHERE user_id = ? AND provider NOT IN (${have})`).bind(user, other, user),
        env.DB.prepare("DELETE FROM identities WHERE user_id = ?").bind(other),
        env.DB.prepare("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL").bind(t, other),
        env.DB.prepare("UPDATE users SET deleted_at = ? WHERE id = ?").bind(t, other)
      ]);
    } else {
      await env.DB.prepare("INSERT INTO identities (provider, subject, user_id, email, created_at) VALUES (?, ?, ?, ?, ?)").bind(provider, subject2, user, address, t).run();
    }
    await env.DB.prepare("INSERT INTO audit (user_id, kind, detail, ip_hash, time) VALUES (?, 'link', ?, NULL, ?)").bind(user, owner2 ? `${provider} (from an empty account)` : provider, t).run();
  }
  if (appleId && b.provider === "apple") await keep(env, user, appleId, b.authorization_code);
  return signInsOf(env, user);
}
__name(link, "link");
async function unlink(env, user, provider) {
  if (!PROVIDERS.includes(provider)) fail("bad_request", "provider");
  const all2 = await signInsOf(env, user);
  if (!all2.some((s) => s.provider === provider)) return all2;
  if (all2.length < 2) fail("forbidden", "this is the only way to sign in to this account; add another first");
  if (provider === "apple") await revoke(env, user);
  await env.DB.batch([
    env.DB.prepare("DELETE FROM identities WHERE user_id = ? AND provider = ?").bind(user, provider),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, ip_hash, time) VALUES (?, 'unlink', ?, NULL, ?)").bind(user, provider, now())
  ]);
  return signInsOf(env, user);
}
__name(unlink, "unlink");
var WEB_COOKIE = "__Host-quiet_session";
function webToken(env, req) {
  if (!env.PUBLIC_WEB) return null;
  const url = new URL(req.url);
  if (url.origin !== env.PUBLIC_WEB) return null;
  const origin = req.headers.get("Origin");
  const read = (req.method === "GET" || req.method === "HEAD") && req.headers.get("Upgrade")?.toLowerCase() !== "websocket";
  const site = req.headers.get("Sec-Fetch-Site");
  if (origin ? origin !== env.PUBLIC_WEB : read ? site !== null && site !== "same-origin" && site !== "none" : site !== "same-origin") return null;
  for (const part of (req.headers.get("Cookie") ?? "").split(";")) {
    const i = part.indexOf("=");
    if (i > 0 && part.slice(0, i).trim() === WEB_COOKIE) return part.slice(i + 1).trim().match(/^qs_[a-z2-7]{20,80}$/)?.[0] ?? null;
  }
  return null;
}
__name(webToken, "webToken");
function socketBearer(req) {
  if (req.headers.get("Upgrade")?.toLowerCase() !== "websocket") return void 0;
  for (const p of (req.headers.get("Sec-WebSocket-Protocol") ?? "").split(",")) {
    const m = p.trim().match(/^bearer\.(qs_[a-z2-7]{20,80})$/);
    if (m) return m[1];
  }
  return void 0;
}
__name(socketBearer, "socketBearer");
function webDevice(req) {
  const d = req.headers.get("Quiet-Device") ?? new URL(req.url).searchParams.get("device") ?? "";
  return /^[A-Za-z0-9-]{8,64}$/.test(d) ? d : "web";
}
__name(webDevice, "webDevice");
var SEEN_EVERY = 6e4;
async function authenticate(env, req, ctx) {
  const bearer = req.headers.get("Authorization")?.match(/^Bearer (qs_[a-z2-7]+)$/)?.[1] ?? (env.MODE === "selfhost" ? socketBearer(req) : void 0);
  const web = bearer ? null : webToken(env, req);
  const token = bearer ?? web;
  if (!token) return fail("unauthorized", "sign in");
  const hash = await sha256hex(token);
  const s = await env.DB.prepare("SELECT s.user_id, s.kind, s.device_id, s.device_name, s.last_seen, s.expires_at, s.revoked_at, u.deleted_at FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ?").bind(hash).first();
  const t = now();
  if (!s || s.revoked_at || s.deleted_at || s.expires_at < t || web && s.kind !== "web") return fail("unauthorized", "the sign-in ran out; sign in again");
  if (t - s.last_seen > SEEN_EVERY) {
    ctx.waitUntil(env.DB.prepare("UPDATE sessions SET last_seen = ?, expires_at = ? WHERE token_hash = ?").bind(t, t + LIFETIME[s.kind], hash).run());
  }
  const device = web ? webDevice(req) : s.device_id;
  if (web && !s.device_id && device !== "web") ctx.waitUntil(env.DB.prepare("UPDATE sessions SET device_id = ? WHERE token_hash = ? AND device_id = ''").bind(device, hash).run());
  return { user: s.user_id, session: hash, device, device_name: s.device_name ?? "", web: !!web };
}
__name(authenticate, "authenticate");

// src/account.ts
import { DurableObject as DurableObject3 } from "cloudflare:workers";

// src/keys.ts
var MAX_KEY_BYTES = 256 * 1024;
var PAIR_MS = 10 * 6e4;
var PAIR_MESSAGES = 16;
var text2 = /* @__PURE__ */ __name((v, max = MAX_KEY_BYTES) => typeof v === "string" && v.length > 0 && v.length <= max, "text");
var epoch = /* @__PURE__ */ __name((v) => Number.isSafeInteger(v) && v >= 0 && v < 2 ** 32, "epoch");
var recipient = /* @__PURE__ */ __name((v) => typeof v === "string" && /^[0-9a-f]{16,128}$/.test(v), "recipient");
async function keyLog(env, user, after) {
  const rows = (await env.DB.prepare("SELECT seq, body FROM key_log WHERE user_id = ? AND seq > ? ORDER BY seq LIMIT 1000").bind(user, after).all()).results;
  return { records: rows.map((r) => ({ seq: r.seq, body: r.body })) };
}
__name(keyLog, "keyLog");
async function appendKey(env, user, req) {
  const b = await body(req);
  if (!b || !Number.isSafeInteger(b.seq) || b.seq < 1 || !text2(b.body)) fail("bad_request", "seq and body");
  const last = (await env.DB.prepare("SELECT MAX(seq) AS n FROM key_log WHERE user_id = ?").bind(user).first())?.n ?? 0;
  if (b.seq !== last + 1) fail("head_moved", "the device list moved on", { head: { commit: null, seq: last } });
  try {
    await env.DB.prepare("INSERT INTO key_log (user_id, seq, body, created_at) VALUES (?, ?, ?, ?)").bind(user, b.seq, b.body, now()).run();
  } catch {
    fail("head_moved", "the device list moved on");
  }
  return keyLog(env, user, b.seq - 1);
}
__name(appendKey, "appendKey");
async function keyBoxes(env, user) {
  const rows = (await env.DB.prepare("SELECT epoch, recipient, box FROM key_boxes WHERE user_id = ? ORDER BY epoch, recipient").bind(user).all()).results;
  return { boxes: rows.map((r) => ({ epoch: r.epoch, recipient: r.recipient, box: r.box })) };
}
__name(keyBoxes, "keyBoxes");
async function putKeyBoxes(env, user, req) {
  const b = await body(req);
  const boxes = b?.boxes ?? [], remove = b?.remove ?? [];
  if (!Array.isArray(boxes) || !Array.isArray(remove) || boxes.length + remove.length > 100) fail("bad_request", "boxes and remove: up to 100");
  if (!boxes.every((x) => epoch(x?.epoch) && recipient(x?.recipient) && text2(x?.box, 64 * 1024))) fail("bad_request", "a box");
  if (!remove.every((x) => epoch(x?.epoch) && recipient(x?.recipient))) fail("bad_request", "a box to remove");
  const t = now();
  await env.DB.batch([
    ...boxes.map((x) => env.DB.prepare("INSERT OR REPLACE INTO key_boxes (user_id, epoch, recipient, box, created_at) VALUES (?, ?, ?, ?, ?)").bind(user, x.epoch, x.recipient, x.box, t)),
    ...remove.map((x) => env.DB.prepare("DELETE FROM key_boxes WHERE user_id = ? AND epoch = ? AND recipient = ?").bind(user, x.epoch, x.recipient))
  ]);
  return keyBoxes(env, user);
}
__name(putKeyBoxes, "putKeyBoxes");
async function libraryKeys(env, lib) {
  const rows = (await env.DB.prepare("SELECT epoch, box FROM library_keys WHERE library_id = ? ORDER BY epoch").bind(lib).all()).results;
  return { keys: rows.map((r) => ({ epoch: r.epoch, box: r.box })) };
}
__name(libraryKeys, "libraryKeys");
function checkLibraryKeys(keys2) {
  if (!Array.isArray(keys2) || keys2.length > 100 || !keys2.every((k) => epoch(k?.epoch) && text2(k?.box, 4096))) fail("bad_request", "keys: up to 100 of {epoch, box}");
  return keys2;
}
__name(checkLibraryKeys, "checkLibraryKeys");
async function putLibraryKeys(env, lib, keys2) {
  const t = now();
  if (keys2.length) await env.DB.batch(keys2.map((k) => env.DB.prepare("INSERT OR IGNORE INTO library_keys (library_id, epoch, box, created_at) VALUES (?, ?, ?, ?)").bind(lib, k.epoch, k.box, t)));
  return libraryKeys(env, lib);
}
__name(putLibraryKeys, "putLibraryKeys");
function pairAnswer(r) {
  if (r && typeof r === "object" && "error" in r) {
    const e = r.error;
    return fail(e, e === "not_found" ? "no such pairing, or it ran out" : e === "rate_limited" ? "too many pairings or messages" : e === "forbidden" ? "this pairing is between two other devices" : "body", e === "rate_limited" ? { retry_after: 60 } : {});
  }
  return r;
}
__name(pairAnswer, "pairAnswer");
function pairTables(sql) {
  sql.exec(`CREATE TABLE IF NOT EXISTS pair_boxes (id TEXT PRIMARY KEY, expires INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS pair_messages (id TEXT NOT NULL, n INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY (id, n));`);
  for (const c of ["owner TEXT", "owner_role TEXT", "peer TEXT", "peer_role TEXT"]) {
    try {
      sql.exec(`ALTER TABLE pair_boxes ADD COLUMN ${c}`);
    } catch {
    }
  }
}
__name(pairTables, "pairTables");
function openPair(sql, id, session) {
  const t = Date.now();
  sql.exec("DELETE FROM pair_messages WHERE id IN (SELECT id FROM pair_boxes WHERE expires < ?)", t);
  sql.exec("DELETE FROM pair_boxes WHERE expires < ?", t);
  sql.exec("DELETE FROM pair_messages WHERE id IN (SELECT id FROM pair_boxes WHERE owner = ?)", session);
  sql.exec("DELETE FROM pair_boxes WHERE owner = ?", session);
  if (sql.exec("SELECT COUNT(*) AS n FROM pair_boxes").one().n >= 5) return { error: "rate_limited" };
  sql.exec("INSERT INTO pair_boxes (id, expires, owner) VALUES (?, ?, ?)", id, t + PAIR_MS, session);
  return { id, expires: t + PAIR_MS };
}
__name(openPair, "openPair");
var live = /* @__PURE__ */ __name((sql, id) => {
  const r = sql.exec("SELECT expires FROM pair_boxes WHERE id = ?", id).toArray()[0];
  return !!r && r.expires >= Date.now();
}, "live");
function postPair(sql, id, msg, session) {
  if (!live(sql, id)) return { error: "not_found" };
  if (!text2(msg, 64 * 1024)) return { error: "bad_request" };
  const role = msg.slice(0, 2);
  if (role !== "h:" && role !== "n:") return { error: "bad_request" };
  const b = sql.exec("SELECT owner, owner_role, peer, peer_role FROM pair_boxes WHERE id = ?", id).one();
  const other = /* @__PURE__ */ __name((r) => r !== null && r === role, "other");
  if (b.owner === session || b.owner === null) {
    if (b.owner_role !== null ? b.owner_role !== role : other(b.peer_role)) return { error: "forbidden" };
    if (b.owner_role === null) sql.exec("UPDATE pair_boxes SET owner = ?, owner_role = ? WHERE id = ?", session, role, id);
  } else if (b.peer === null || b.peer === session) {
    if (b.peer_role !== null ? b.peer_role !== role : other(b.owner_role)) return { error: "forbidden" };
    if (b.peer === null) sql.exec("UPDATE pair_boxes SET peer = ?, peer_role = ? WHERE id = ?", session, role, id);
  } else return { error: "forbidden" };
  const n = sql.exec("SELECT COUNT(*) AS n FROM pair_messages WHERE id = ?", id).one().n + 1;
  if (n > PAIR_MESSAGES) return { error: "rate_limited" };
  sql.exec("INSERT INTO pair_messages (id, n, body) VALUES (?, ?, ?)", id, n, msg);
  return { messages: [{ n, body: msg }] };
}
__name(postPair, "postPair");
function readPair(sql, id, after) {
  if (!live(sql, id)) return { error: "not_found" };
  return { messages: sql.exec("SELECT n, body FROM pair_messages WHERE id = ? AND n > ? ORDER BY n", id, after).toArray().map((r) => ({ n: r.n, body: r.body })) };
}
__name(readPair, "readPair");
function listPairs(sql) {
  return { pairings: sql.exec("SELECT id, expires FROM pair_boxes WHERE expires >= ? ORDER BY expires DESC", Date.now()).toArray().map((r) => ({ id: r.id, expires: r.expires })) };
}
__name(listPairs, "listPairs");
function closePair(sql, id, session) {
  const b = sql.exec("SELECT owner, peer FROM pair_boxes WHERE id = ?", id).toArray()[0];
  if (b && b.owner !== session && b.peer !== session && b.owner !== null) return;
  sql.exec("DELETE FROM pair_messages WHERE id = ?", id);
  sql.exec("DELETE FROM pair_boxes WHERE id = ?", id);
}
__name(closePair, "closePair");

// src/blobs.ts
import { DurableObject as DurableObject2 } from "cloudflare:workers";
var PIECE = 1024 * 1024;
var CALL = 8 * 1024 * 1024;
var Blobs = class extends DurableObject2 {
  static {
    __name(this, "Blobs");
  }
  sql;
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS blobs (key TEXT PRIMARY KEY, size INTEGER NOT NULL, uploaded INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS pieces (key TEXT NOT NULL, n INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY (key, n));
      CREATE TABLE IF NOT EXISTS uploads (id TEXT PRIMARY KEY, key TEXT NOT NULL, created INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS parts (id TEXT NOT NULL, part INTEGER NOT NULL, n INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY (id, part, n));`);
  }
  /** Starts (`at` 0) or continues writing `key`; `done` makes it visible with its size. */
  write(key, at, bytes, done) {
    this.ctx.storage.transactionSync(() => {
      if (at === 0) {
        this.sql.exec("DELETE FROM pieces WHERE key = ?", key);
        this.sql.exec("DELETE FROM blobs WHERE key = ?", key);
      }
      const b = new Uint8Array(bytes);
      for (let i = 0; i < b.length; i += PIECE) this.sql.exec("INSERT OR REPLACE INTO pieces (key, n, bytes) VALUES (?, ?, ?)", key, (at + i) / PIECE, b.subarray(i, i + PIECE));
      if (done) this.sql.exec("INSERT OR REPLACE INTO blobs (key, size, uploaded) VALUES (?, ?, ?)", key, at + b.length, Date.now());
    });
  }
  size(key) {
    return this.sql.exec("SELECT size FROM blobs WHERE key = ?", key).toArray()[0]?.size ?? null;
  }
  /** `len` bytes of `key` from `off` (clamped to its end); null when there is no such blob. */
  read(key, off, len) {
    const size = this.size(key);
    if (size === null) return null;
    const end2 = Math.min(size, off + Math.max(0, len));
    if (end2 <= off) return new ArrayBuffer(0);
    const out = new Uint8Array(end2 - off);
    const rows = this.sql.exec("SELECT n, bytes FROM pieces WHERE key = ? AND n >= ? AND n <= ? ORDER BY n", key, Math.floor(off / PIECE), Math.floor((end2 - 1) / PIECE)).toArray();
    for (const r of rows) {
      const p = new Uint8Array(r.bytes), start2 = r.n * PIECE;
      const from = Math.max(off, start2), to = Math.min(end2, start2 + p.length);
      if (to > from) out.set(p.subarray(from - start2, to - start2), from - off);
    }
    return out.buffer;
  }
  remove(keys2) {
    this.ctx.storage.transactionSync(() => {
      for (const k of keys2) {
        this.sql.exec("DELETE FROM pieces WHERE key = ?", k);
        this.sql.exec("DELETE FROM blobs WHERE key = ?", k);
      }
    });
  }
  /** Keys after `after` under `prefix`, in order, `limit` of them. */
  list(prefix, after, limit) {
    return this.sql.exec("SELECT key, size, uploaded FROM blobs WHERE key > ? AND substr(key, 1, ?) = ? ORDER BY key LIMIT ?", after, prefix.length, prefix, limit).toArray().map((r) => ({ key: r.key, size: r.size, uploaded: r.uploaded }));
  }
  // ---- multipart (exports) ----
  startUpload(key) {
    const id = crypto.randomUUID();
    this.sql.exec("INSERT INTO uploads (id, key, created) VALUES (?, ?, ?)", id, key, Date.now());
    return id;
  }
  /** Part `part` of upload `id`, from `at` of it (a part may come in several calls). */
  writePart(id, part, at, bytes) {
    if (!this.sql.exec("SELECT 1 FROM uploads WHERE id = ?", id).toArray().length) throw new Error("no such upload");
    this.ctx.storage.transactionSync(() => {
      if (at === 0) this.sql.exec("DELETE FROM parts WHERE id = ? AND part = ?", id, part);
      const b = new Uint8Array(bytes);
      for (let i = 0; i < b.length; i += PIECE) this.sql.exec("INSERT OR REPLACE INTO parts (id, part, n, bytes) VALUES (?, ?, ?, ?)", id, part, (at + i) / PIECE, b.subarray(i, i + PIECE));
    });
  }
  /** The parts, in the order given, become the blob; pieces are re-cut to PIECE on the way. */
  complete(id, parts) {
    const up = this.sql.exec("SELECT key FROM uploads WHERE id = ?", id).toArray()[0];
    if (!up) throw new Error("no such upload");
    const key = up.key;
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM pieces WHERE key = ?", key);
      let pos = 0, carry = new Uint8Array(0);
      const flush = /* @__PURE__ */ __name((last) => {
        while (carry.length >= PIECE || last && carry.length) {
          const take2 = carry.subarray(0, PIECE);
          this.sql.exec("INSERT INTO pieces (key, n, bytes) VALUES (?, ?, ?)", key, pos / PIECE, take2);
          pos += take2.length;
          carry = carry.slice(take2.length);
        }
      }, "flush");
      for (const p of parts) {
        for (const r of this.sql.exec("SELECT bytes FROM parts WHERE id = ? AND part = ? ORDER BY n", id, p).toArray()) {
          const b = new Uint8Array(r.bytes), c = new Uint8Array(carry.length + b.length);
          c.set(carry);
          c.set(b, carry.length);
          carry = c;
          flush(false);
        }
      }
      flush(true);
      this.sql.exec("INSERT OR REPLACE INTO blobs (key, size, uploaded) VALUES (?, ?, ?)", key, pos, Date.now());
      this.sql.exec("DELETE FROM parts WHERE id = ?", id);
      this.sql.exec("DELETE FROM uploads WHERE id = ?", id);
    });
  }
  abort(id) {
    this.sql.exec("DELETE FROM parts WHERE id = ?", id);
    this.sql.exec("DELETE FROM uploads WHERE id = ?", id);
  }
  /** Bytes kept, for the server's status. */
  stored() {
    return this.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM blobs").one().n;
  }
};
function bytesOf(v) {
  if (v instanceof Uint8Array) return v;
  if (v instanceof ArrayBuffer) return new Uint8Array(v);
  if (ArrayBuffer.isView(v)) return new Uint8Array(v.buffer, v.byteOffset, v.byteLength);
  if (typeof v === "string") return new TextEncoder().encode(v);
  if (v instanceof ReadableStream) return new Response(v).arrayBuffer().then((b) => new Uint8Array(b));
  if (v instanceof Blob) return v.arrayBuffer().then((b) => new Uint8Array(b));
  throw new Error("unsupported value");
}
__name(bytesOf, "bytesOf");
function stored2(key, size, b) {
  return {
    key,
    size,
    etag: "",
    httpEtag: "",
    uploaded: /* @__PURE__ */ new Date(),
    get body() {
      return new Response(b).body;
    },
    arrayBuffer: /* @__PURE__ */ __name(async () => b, "arrayBuffer"),
    text: /* @__PURE__ */ __name(async () => new TextDecoder().decode(b), "text")
  };
}
__name(stored2, "stored");
async function sendPart(s, id, part, b) {
  if (!b.length) {
    await s.writePart(id, part, 0, new ArrayBuffer(0));
    return;
  }
  for (let at = 0; at < b.length; at += CALL) await s.writePart(id, part, at, b.slice(at, at + CALL).buffer);
}
__name(sendPart, "sendPart");
function upload(at, key, uploadId) {
  return {
    key,
    uploadId,
    async uploadPart(partNumber, value) {
      await sendPart(at(), uploadId, partNumber, await bytesOf(value));
      return { partNumber, etag: String(partNumber) };
    },
    async complete(parts) {
      await at().complete(uploadId, parts.map((p) => p.partNumber));
      return null;
    },
    async abort() {
      await at().abort(uploadId);
    }
  };
}
__name(upload, "upload");
var made = /* @__PURE__ */ new WeakSet();
var isDoBucket = /* @__PURE__ */ __name((b) => typeof b === "object" && b !== null && made.has(b), "isDoBucket");
function doBucket(ns, hint) {
  const id = ns.idFromName("blobs"), opts = hint ? { locationHint: hint } : void 0;
  const at = /* @__PURE__ */ __name(() => ns.get(id, opts), "at");
  const bucket = {
    async put(key, value) {
      const s = at();
      const b = await bytesOf(value);
      if (b.length <= CALL) await s.write(key, 0, b.slice().buffer, true);
      else for (let at2 = 0; at2 < b.length; at2 += CALL) await s.write(key, at2, b.slice(at2, at2 + CALL).buffer, at2 + CALL >= b.length);
      return { key, size: b.length };
    },
    async get(key, opts2) {
      const s = at();
      const size = await s.size(key);
      if (size === null) return null;
      const off = opts2?.range?.offset ?? 0, len = opts2?.range?.length ?? size - off;
      const parts = [];
      for (let at2 = off; at2 < Math.min(size, off + len); at2 += CALL) {
        const b = await s.read(key, at2, Math.min(CALL, off + len - at2));
        if (b === null) return null;
        parts.push(new Uint8Array(b));
      }
      const all2 = new Uint8Array(parts.reduce((n, p2) => n + p2.length, 0));
      let p = 0;
      for (const x of parts) {
        all2.set(x, p);
        p += x.length;
      }
      return stored2(key, size, all2.buffer);
    },
    async head(key) {
      const size = await at().size(key);
      return size === null ? null : { key, size };
    },
    async delete(keys2) {
      const k = Array.isArray(keys2) ? keys2 : [keys2];
      const s = at();
      for (let i = 0; i < k.length; i += 500) await s.remove(k.slice(i, i + 500));
    },
    async list(o) {
      const limit = Math.min(1e3, o?.limit ?? 1e3);
      const rows = await at().list(o?.prefix ?? "", o?.cursor ?? "", limit + 1);
      const objects = rows.slice(0, limit).map((r) => ({ key: r.key, size: r.size, uploaded: new Date(r.uploaded) }));
      const truncated = rows.length > limit;
      return { objects, truncated, cursor: truncated ? objects[objects.length - 1].key : void 0, delimitedPrefixes: [] };
    },
    async createMultipartUpload(key) {
      const s = at();
      return upload(at, key, await s.startUpload(key));
    },
    resumeMultipartUpload(key, uploadId) {
      return upload(at, key, uploadId);
    }
  };
  made.add(bucket);
  return bucket;
}
__name(doBucket, "doBucket");
var hintedNs = /* @__PURE__ */ new WeakSet();
function hinted(ns, hint) {
  if (hintedNs.has(ns)) return ns;
  const p = new Proxy(ns, {
    get(t, k) {
      if (k === "get") return (id, o) => t.get(id, { locationHint: hint, ...o });
      const v = Reflect.get(t, k);
      return typeof v === "function" ? v.bind(t) : v;
    }
  });
  hintedNs.add(p);
  return p;
}
__name(hinted, "hinted");
function withObjects(env) {
  const hint = env.LOCATION_HINT || void 0;
  if (hint) {
    const e = env;
    for (const k of ["ACCOUNT", "LIBRARY", "LIMITER"]) if (e[k]) e[k] = hinted(e[k], hint);
  }
  if (!env.OBJECTS && env.BLOBS) env.OBJECTS = doBucket(env.BLOBS, hint);
  return env;
}
__name(withObjects, "withObjects");

// src/migrations.gen.ts
var MIGRATIONS = [
  {
    "name": "0001_init.sql",
    "sql": "-- Accounts, sign-ins and indexes (docs/design/cloud-sync.md \xA74.1). Files\n-- themselves live in R2; heads and commit logs in each library's Durable Object.\n\nCREATE TABLE users (\n  id TEXT PRIMARY KEY,\n  email TEXT NOT NULL,\n  name TEXT NOT NULL DEFAULT '',\n  picture TEXT,\n  plan TEXT NOT NULL DEFAULT 'beta',\n  region TEXT NOT NULL DEFAULT 'global',\n  quota_bytes INTEGER NOT NULL,\n  created_at INTEGER NOT NULL,\n  deleted_at INTEGER\n);\n\n-- One row per way of signing in; only 'google' for now.\nCREATE TABLE identities (\n  provider TEXT NOT NULL,\n  subject TEXT NOT NULL,\n  user_id TEXT NOT NULL REFERENCES users(id),\n  email TEXT NOT NULL,\n  created_at INTEGER NOT NULL,\n  PRIMARY KEY (provider, subject)\n);\nCREATE INDEX identities_user ON identities(user_id);\n\n-- Only the SHA-256 of a token is kept.\nCREATE TABLE sessions (\n  token_hash TEXT PRIMARY KEY,\n  user_id TEXT NOT NULL REFERENCES users(id),\n  kind TEXT NOT NULL,              -- 'app' | 'cli' | 'web'\n  device_id TEXT NOT NULL DEFAULT '',\n  device_name TEXT NOT NULL DEFAULT '',\n  platform TEXT NOT NULL DEFAULT '',\n  app_version TEXT NOT NULL DEFAULT '',\n  created_at INTEGER NOT NULL,\n  last_seen INTEGER NOT NULL,\n  expires_at INTEGER NOT NULL,\n  revoked_at INTEGER\n);\nCREATE INDEX sessions_user ON sessions(user_id);\n\nCREATE TABLE libraries (\n  id TEXT PRIMARY KEY,\n  user_id TEXT NOT NULL REFERENCES users(id),\n  name TEXT NOT NULL,\n  format INTEGER NOT NULL,\n  enc TEXT NOT NULL DEFAULT 'none',\n  region TEXT NOT NULL DEFAULT 'global',\n  head TEXT,\n  created_at INTEGER NOT NULL,\n  updated_at INTEGER NOT NULL,\n  deleted_at INTEGER,\n  bytes INTEGER NOT NULL DEFAULT 0,\n  files INTEGER NOT NULL DEFAULT 0\n);\nCREATE INDEX libraries_user ON libraries(user_id);\n\n-- Every path a commit changed, for a file's history in one query (\xA75.2).\nCREATE TABLE file_versions (\n  library_id TEXT NOT NULL,\n  path TEXT NOT NULL,\n  seq INTEGER NOT NULL,\n  commit_sha TEXT NOT NULL,\n  sha TEXT,                        -- NULL: removed\n  size INTEGER NOT NULL DEFAULT 0,\n  time INTEGER NOT NULL,\n  device_name TEXT NOT NULL DEFAULT '',\n  PRIMARY KEY (library_id, path, seq)\n);\n\n-- Account-level events: sign-in, deletion, export, restore. No contents.\nCREATE TABLE audit (\n  id INTEGER PRIMARY KEY AUTOINCREMENT,\n  user_id TEXT,\n  kind TEXT NOT NULL,\n  detail TEXT NOT NULL DEFAULT '',\n  ip_hash TEXT,\n  time INTEGER NOT NULL\n);\nCREATE INDEX audit_user ON audit(user_id, time);\n"
  },
  {
    "name": "0002_lifecycle.sql",
    "sql": "-- Restore, deletion, export and garbage collection (docs/design/cloud-sync.md\n-- \xA75.2\u20135.5). The work itself runs in each account's Durable Object (alarms);\n-- an hourly Cron finds what is due.\n\n-- When the account's garbage collection last finished; the Cron nudges accounts it has missed.\nALTER TABLE users ADD COLUMN gc_at INTEGER;\nCREATE INDEX users_deleted ON users(deleted_at) WHERE deleted_at IS NOT NULL;\nCREATE INDEX users_gc ON users(gc_at);\n\n-- The head's seq, so the index written after a head move never goes back to an older one.\nALTER TABLE libraries ADD COLUMN seq INTEGER NOT NULL DEFAULT 0;\nCREATE INDEX libraries_deleted ON libraries(deleted_at) WHERE deleted_at IS NOT NULL;\n\n-- Thinning removes a commit's rows by seq.\nCREATE INDEX file_versions_seq ON file_versions(library_id, seq);\n\n-- Data exports: a zip in R2 under exports/<user id>/, downloadable once, for 24 hours.\nCREATE TABLE exports (\n  id TEXT PRIMARY KEY,\n  user_id TEXT NOT NULL,\n  status TEXT NOT NULL,            -- 'running' | 'ready' | 'downloaded' | 'expired' | 'failed'\n  history INTEGER NOT NULL DEFAULT 0,\n  r2_key TEXT NOT NULL,\n  token_hash TEXT,                 -- SHA-256 of the current one-time link's token\n  bytes INTEGER NOT NULL DEFAULT 0,\n  files INTEGER NOT NULL DEFAULT 0,\n  created_at INTEGER NOT NULL,\n  ready_at INTEGER,\n  expires_at INTEGER\n);\nCREATE INDEX exports_user ON exports(user_id, created_at);\nCREATE INDEX exports_expiry ON exports(status, expires_at);\n"
  },
  {
    "name": "0003_allowlist.sql",
    "sql": `-- The closed beta (docs/design/cloud-security-review.md H3): who may make an account.
-- An entry is an email (lowercase) or "@domain" for every address there (test accounts).
-- Checked only when an account is first made; existing accounts keep working. Managed with
-- cloud/scripts/allowlist.sh (wrangler d1 execute); SIGNUP=open on the api Worker turns it off.
CREATE TABLE allowlist (
  entry TEXT PRIMARY KEY,
  note TEXT NOT NULL DEFAULT '',
  added_at INTEGER NOT NULL
);
`
  },
  {
    "name": "0004_apple.sql",
    "sql": "-- Sign in with Apple (api/src/apple.ts): the refresh token Apple hands for an authorization code,\n-- sealed (AES-GCM, key derived from the .p8), kept only to revoke the app's authorization at Apple\n-- when the account is deleted (App Store Review 5.1.1(v)). One per Apple identity.\nCREATE TABLE apple_tokens (\n  subject TEXT PRIMARY KEY,\n  user_id TEXT NOT NULL REFERENCES users(id),\n  client_id TEXT NOT NULL,\n  refresh_sealed TEXT NOT NULL,\n  created_at INTEGER NOT NULL\n);\nCREATE INDEX apple_tokens_user ON apple_tokens(user_id);\n"
  },
  {
    "name": "0005_email.sql",
    "sql": "-- Signing in with an email code (api/src/email.ts): at most one code waiting per address, kept\n-- only as an HMAC (keyed by the EMAIL_CODE_SECRET secret), good for ten minutes and five tries,\n-- deleted when used. The identity itself is an `identities` row with provider 'email' and the\n-- lowercased address as its subject.\nCREATE TABLE email_codes (\n  email TEXT PRIMARY KEY,\n  code_hash TEXT NOT NULL,\n  tries INTEGER NOT NULL DEFAULT 0,\n  created_at INTEGER NOT NULL,\n  expires_at INTEGER NOT NULL\n);\n"
  },
  {
    "name": "0006_selfhost.sql",
    "sql": "-- A server on someone's own Cloudflare account (docs/design/cloud-self-host.md): its key and\n-- one-time pairing codes. Empty tables on Quiet's own service, which never reads them.\nCREATE TABLE IF NOT EXISTS selfhost (\n  k TEXT PRIMARY KEY,              -- key_hash (SHA-256 of the server key), key_set_at\n  v TEXT NOT NULL\n);\n\n-- Codes a connected device makes for another (POST /v1/pair): good once, for ten minutes.\nCREATE TABLE IF NOT EXISTS pair_codes (\n  hash TEXT PRIMARY KEY,           -- SHA-256 of the code\n  created_at INTEGER NOT NULL,\n  expires_at INTEGER NOT NULL,\n  used_at INTEGER,\n  by_session TEXT NOT NULL DEFAULT ''\n);\n"
  },
  {
    "name": "0007_e2ee.sql",
    "sql": "-- End-to-end encrypted libraries (docs/design/cloud-e2ee.md \xA77). The service keeps these for the\n-- devices and reads none of them: records and boxes are signed or sealed by the devices.\n\n-- The account's device list: signed, hash-chained records (\xA75.3), appended at the end only.\nCREATE TABLE IF NOT EXISTS key_log (\n  user_id TEXT NOT NULL,\n  seq INTEGER NOT NULL,\n  body TEXT NOT NULL,              -- the record as the device wrote it (JSON, base64 inside)\n  created_at INTEGER NOT NULL,\n  PRIMARY KEY (user_id, seq)\n);\n\n-- The account root key, sealed to each recipient (a device, the recovery key, the password) per epoch.\nCREATE TABLE IF NOT EXISTS key_boxes (\n  user_id TEXT NOT NULL,\n  epoch INTEGER NOT NULL,\n  recipient TEXT NOT NULL,         -- the recipient's X-Wing key fingerprint\n  box TEXT NOT NULL,\n  created_at INTEGER NOT NULL,\n  PRIMARY KEY (user_id, epoch, recipient)\n);\n\n-- Each encrypted library's key per epoch, wrapped under the account root key.\nCREATE TABLE IF NOT EXISTS library_keys (\n  library_id TEXT NOT NULL,\n  epoch INTEGER NOT NULL,\n  box TEXT NOT NULL,\n  created_at INTEGER NOT NULL,\n  PRIMARY KEY (library_id, epoch)\n);\n\n-- An encrypted library's name and counts, sealed (its `name` is empty); when its plaintext was let go of.\nALTER TABLE libraries ADD COLUMN meta TEXT;\nALTER TABLE libraries ADD COLUMN plaintext_purged_at INTEGER;\n"
  }
];

// src/selfhost.ts
var OWNER = "u_owner";
var MIN_KEY = 16;
var PAIR_MINUTES = 10;
var DEFAULT_QUOTA = { do: 4 * 1024 ** 3, r2: 9 * 1024 ** 3 };
var selfhost = /* @__PURE__ */ __name((env) => env.MODE === "selfhost", "selfhost");
var newKey = /* @__PURE__ */ __name(() => `qk_${newId("")}${newId("")}`.slice(0, 55), "newKey");
var migrated = null;
function migrate(env) {
  migrated ??= run(env).catch((e) => {
    migrated = null;
    throw e;
  });
  return migrated;
}
__name(migrate, "migrate");
function statements(sql) {
  return sql.split("\n").map((l) => l.replace(/--.*$/, "")).join("\n").split(/;\s*(?:\n|$)/).map((s) => s.trim()).filter(Boolean);
}
__name(statements, "statements");
async function applied(env) {
  const read = /* @__PURE__ */ __name(async () => new Set((await env.DB.prepare("SELECT name FROM d1_migrations").all()).results.map((r) => r.name)), "read");
  try {
    return await read();
  } catch {
    await env.DB.prepare("CREATE TABLE IF NOT EXISTS d1_migrations (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE, applied_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP)").run();
    return read();
  }
}
__name(applied, "applied");
async function run(env) {
  for (let tries = 0; ; tries++) {
    const done = await applied(env);
    const todo = MIGRATIONS.filter((m) => !done.has(m.name));
    if (!todo.length) return;
    try {
      for (const m of todo) await env.DB.batch([...statements(m.sql).map((s) => env.DB.prepare(s)), env.DB.prepare("INSERT INTO d1_migrations (name) VALUES (?)").bind(m.name)]);
      return;
    } catch (e) {
      if (tries >= 2) throw e;
    }
  }
}
__name(run, "run");
async function setting(env, k) {
  return (await env.DB.prepare("SELECT v FROM selfhost WHERE k = ?").bind(k).first())?.v ?? null;
}
__name(setting, "setting");
async function keyState(env) {
  const hash = await setting(env, "key_hash").catch((e) => {
    if (/no such table/i.test(String(e))) return null;
    throw e;
  });
  if (hash) return { hash, state: "set" };
  const k = env.QUIET_KEY?.trim();
  if (!k) return { hash: null, state: "missing" };
  if (k.length < MIN_KEY) return { hash: null, state: "weak" };
  return { hash: await sha256hex(k), state: "set" };
}
__name(keyState, "keyState");
function same(a, b) {
  if (a.length !== b.length) return false;
  let d = 0;
  for (let i = 0; i < a.length; i++) d |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return d === 0;
}
__name(same, "same");
async function setKey(env, key, by) {
  const t = now();
  await env.DB.batch([
    env.DB.prepare("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_hash', ?)").bind(await sha256hex(key)),
    env.DB.prepare("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_set_at', ?)").bind(String(t)),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'key', ?, ?)").bind(OWNER, by, t)
  ]);
}
__name(setKey, "setKey");
async function owner(env) {
  let u = await env.DB.prepare("SELECT id, email, name, picture, plan FROM users WHERE id = ?").bind(OWNER).first();
  if (!u) {
    await env.DB.prepare("INSERT OR IGNORE INTO users (id, email, name, picture, plan, quota_bytes, created_at) VALUES (?, '', 'Quiet', NULL, 'self', ?, ?)").bind(OWNER, quota(env), now()).run();
    u = await env.DB.prepare("SELECT id, email, name, picture, plan FROM users WHERE id = ?").bind(OWNER).first();
  }
  return u;
}
__name(owner, "owner");
function storage(env) {
  return !env.OBJECTS || isDoBucket(env.OBJECTS) ? "do" : "r2";
}
__name(storage, "storage");
function quota(env) {
  const q = Number(env.QUOTA_BYTES);
  return Number.isSafeInteger(q) && q > 0 ? q : DEFAULT_QUOTA[storage(env)];
}
__name(quota, "quota");
async function pair(env, req) {
  const ip = clientIp(req);
  await limitSignIn(env, ip);
  const b = await body(req);
  const secret2 = typeof b?.secret === "string" ? b.secret.trim() : "";
  if (!secret2 || secret2.length > 200) fail("bad_request", "secret");
  const app = req.headers.get(P.headers.app) ?? "";
  if (secret2.startsWith("qp_")) {
    const hash = await sha256hex(secret2), t = now();
    const r = await env.DB.prepare("UPDATE pair_codes SET used_at = ? WHERE hash = ? AND used_at IS NULL AND expires_at > ?").bind(t, hash, t).run();
    if (r.meta.changes !== 1) fail("unauthorized", "this pairing code was used already or has expired; make a new one on a device that's connected");
    return newSession(env, await owner(env), b, app, ip, " pair");
  }
  const k = await keyState(env);
  if (k.state === "weak") fail("forbidden", `the server's key (QUIET_KEY) is shorter than ${MIN_KEY} characters; set a longer one in Cloudflare and try again`);
  if (!k.hash) fail("forbidden", "the server has no key yet: set QUIET_KEY in Cloudflare (Workers \u203A quiet-sync \u203A Settings \u203A Variables and Secrets)");
  if (!same(await sha256hex(secret2), k.hash)) fail("unauthorized", "that isn't this server's key");
  return newSession(env, await owner(env), b, app, ip, " key");
}
__name(pair, "pair");
async function pairCode(env, base, session) {
  const code = `qp_${newId("")}`, t = now(), expires = t + PAIR_MINUTES * 6e4;
  await env.DB.batch([
    env.DB.prepare("DELETE FROM pair_codes WHERE expires_at < ?").bind(t - 864e5),
    env.DB.prepare("INSERT INTO pair_codes (hash, created_at, expires_at, by_session) VALUES (?, ?, ?, ?)").bind(await sha256hex(code), t, expires, session.slice(0, 16))
  ]);
  return { code, link: `${base}/pair#${code}`, expires };
}
__name(pairCode, "pairCode");
async function rotate(env, base) {
  const key = newKey();
  await setKey(env, key, "rotated");
  return { key, link: `${base}/pair#${key}` };
}
__name(rotate, "rotate");
async function info(env) {
  return { version: env.SERVER_VERSION ?? "dev", storage: storage(env), region: env.LOCATION_HINT || "auto", key: (await keyState(env)).state, quota: quota(env) };
}
__name(info, "info");
var lastDue = 0;
function lazyDue(env, ctx, due2) {
  const t = now();
  if (t - lastDue < 36e5) return;
  lastDue = t;
  ctx.waitUntil(due2(env).catch((e) => console.error("due", e)));
}
__name(lazyDue, "lazyDue");
function allowedOrigin(env, req) {
  const o = req.headers.get("Origin");
  if (!o) return null;
  const list = (env.ALLOWED_ORIGINS ?? "https://app.quiet.md").split(",").map((s) => s.trim().replace(/\/$/, "")).filter(Boolean);
  return list.includes(o) ? o : null;
}
__name(allowedOrigin, "allowedOrigin");
var CORS_HEADERS = "Authorization, Content-Type, Quiet-Protocol, Quiet-App, Quiet-Object, Quiet-Device";
function preflight(env, req) {
  const o = allowedOrigin(env, req);
  if (!o) return new Response(null, { status: 403 });
  return new Response(null, { status: 204, headers: { "Access-Control-Allow-Origin": o, "Access-Control-Allow-Methods": "GET, POST, PUT, PATCH, DELETE", "Access-Control-Allow-Headers": CORS_HEADERS, "Access-Control-Max-Age": "86400", Vary: "Origin" } });
}
__name(preflight, "preflight");
function withCors(env, req, r) {
  const o = allowedOrigin(env, req);
  if (!o || r.status === 101) return r;
  const h = new Headers(r.headers);
  h.set("Access-Control-Allow-Origin", o);
  h.set("Access-Control-Expose-Headers", "Quiet-Object, Retry-After");
  h.append("Vary", "Origin");
  return new Response(r.body, { status: r.status, statusText: r.statusText, headers: h });
}
__name(withCors, "withCors");
var esc = /* @__PURE__ */ __name((s) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`), "esc");
var zh = /* @__PURE__ */ __name((req) => /^zh/i.test((req.headers.get("Accept-Language") ?? "").trim()), "zh");
var tr = /* @__PURE__ */ __name((req, z, e) => zh(req) ? z : e, "tr");
function page(req, title, inner, status2 = 200, script = "") {
  const nonce = script ? crypto.randomUUID().replace(/-/g, "") : "";
  const html2 = `<!doctype html><html lang="${zh(req) ? "zh-CN" : "en"}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>${esc(title)}</title>
<style>body{font:15px/1.6 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC",system-ui,sans-serif;max-width:560px;margin:56px auto;padding:0 20px;color:#1f2329;background:#fff}h1{font-size:22px;margin:0 0 6px}p{margin:10px 0}.muted{color:#646a73}code{font:13px ui-monospace,Menlo,monospace;background:#f2f3f5;padding:1px 5px;border-radius:4px}.link{display:block;user-select:all;word-break:break-all;padding:10px 12px;margin:12px 0}dl{display:grid;grid-template-columns:auto 1fr;gap:4px 16px;margin:18px 0}dt{color:#646a73}dd{margin:0}.bad{color:#d83931}.btn{display:inline-block;font:inherit;font-weight:600;color:#fff;background:#1f2329;border:0;border-radius:8px;padding:10px 18px;text-decoration:none;cursor:pointer}input{font:13px ui-monospace,Menlo,monospace;width:100%;box-sizing:border-box;padding:8px 10px;border:1px solid #d0d3d6;border-radius:6px;margin:6px 0 10px}ol{padding-left:20px}@media(prefers-color-scheme:dark){body{background:#1b1b1f;color:#e6e6e6}.muted,dt{color:#9a9ca3}code{background:#2a2b30}.btn{background:#e6e6e6;color:#1b1b1f}input{background:#2a2b30;color:#e6e6e6;border-color:#3a3b40}}</style></head><body>${inner}${script ? `<script nonce="${nonce}">${script}<\/script>` : ""}</body></html>`;
  return new Response(html2, { status: status2, headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store", "Content-Security-Policy": `default-src 'none'; style-src 'unsafe-inline';${script ? ` script-src 'nonce-${nonce}';` : ""} frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, "Referrer-Policy": "no-referrer", "X-Frame-Options": "DENY" } });
}
__name(page, "page");
var CLAIM_MINUTES = 60;
function claimOpen(env, t = Date.now()) {
  const at = Date.parse(env.CF_VERSION_METADATA?.timestamp ?? "");
  return Number.isFinite(at) && t - at >= -6e4 && t - at < CLAIM_MINUTES * 6e4;
}
__name(claimOpen, "claimOpen");
var appLink = /* @__PURE__ */ __name((link2) => `quietmd://open?view=sync&connect=${encodeURIComponent(link2)}`, "appLink");
function linkPage(req, base, key, fresh) {
  const link2 = `${base}/pair#${key}`;
  return page(req, tr(req, "\u8FDE\u63A5\u5230 Quiet", "Connect Quiet"), `<h1>${fresh ? tr(req, "\u670D\u52A1\u5668\u8BBE\u7F6E\u597D\u4E86", "Your server is ready") : tr(req, "\u8FDE\u63A5\u94FE\u63A5", "Connection link")}</h1>
<p>${tr(req, "\u5728\u88C5\u4E86 Quiet \u7684\u7535\u8111\u4E0A\u70B9\u4E0B\u9762\u7684\u6309\u94AE\uFF0CQuiet \u4F1A\u95EE\u300C\u8FDE\u63A5\u5230\u8FD9\u53F0\u670D\u52A1\u5668\uFF1F\u300D\uFF0C\u70B9\u300C\u8FDE\u63A5\u300D\u3002", "On a computer with Quiet, click the button; Quiet asks whether to connect to this server: choose Connect.")}</p>
<p><a class="btn" href="${esc(appLink(link2))}">${tr(req, "\u5728 Quiet \u4E2D\u6253\u5F00", "Open in Quiet")}</a></p>
<p class="muted">${tr(req, "\u6309\u94AE\u6CA1\u53CD\u5E94\uFF0C\u5C31\u590D\u5236\u4E0B\u9762\u8FD9\u884C\uFF0C\u7C98\u8D34\u5230 Quiet \u7684\u300C\u8BBE\u7F6E \u203A \u540C\u6B65 \u203A \u81EA\u5DF1\u7684\u670D\u52A1\u5668 \u203A \u8FDE\u63A5\u5DF2\u6709\u7684\u670D\u52A1\u5668\u300D\uFF1A", "If nothing happens, copy this line and paste it in Quiet: Settings \u203A Sync \u203A Your own server \u203A Connect to a server you have.")}</p>
<code class="link">${esc(link2)}</code>
<p class="muted">${tr(req, '\u8FD9\u4E2A\u94FE\u63A5\u5C31\u662F\u670D\u52A1\u5668\u7684\u94A5\u5319\uFF0C\u53EA\u7528\u5728\u4F60\u81EA\u5DF1\u7684\u8BBE\u5907\u4E0A\u3002\u5173\u6389\u8FD9\u9875\u540E\u5B83\u4E0D\u4F1A\u518D\u663E\u793A\uFF1A\u624B\u673A\u548C\u522B\u7684\u7535\u8111\uFF0C\u5728\u5DF2\u7ECF\u8FDE\u4E0A\u7684\u7535\u8111\u4E0A\u70B9\u300C\u6DFB\u52A0\u8BBE\u5907\u300D\u626B\u7801\u5C31\u884C\u3002\u8FD8\u6CA1\u88C5 Quiet\uFF1F\u5230 <a href="https://quiet.md">quiet.md</a> \u4E0B\u8F7D\u3002', `This link is the server's key: use it only on your own devices. It isn't shown again once you close this page; to add a phone or another computer, choose Add Device on one that's connected and scan its code. No Quiet yet? Get it at <a href="https://quiet.md">quiet.md</a>.`)}</p>`);
}
__name(linkPage, "linkPage");
async function home(env, base, req) {
  const s = await info(env);
  const t = /* @__PURE__ */ __name((z, e) => tr(req, z, e), "t");
  const about = `<h1>${t("Quiet \u540C\u6B65\u670D\u52A1\u5668", "Quiet sync server")}</h1><p class="muted">${t('\u8FD9\u662F\u4F60\u81EA\u5DF1\u7684 <a href="https://quiet.md">Quiet</a> \u540C\u6B65\u670D\u52A1\uFF0C\u5728\u4F60\u7684 Cloudflare \u8D26\u53F7\u91CC\u3002\u7B14\u8BB0\u901A\u8FC7\u5B83\u5728\u4F60\u7684\u8BBE\u5907\u4E4B\u95F4\u540C\u6B65\uFF0C\u6CA1\u6709\u8D26\u53F7\u8981\u767B\u5F55\u3002', 'Your own sync service for <a href="https://quiet.md">Quiet</a>, on your Cloudflare account. Notes sync through here between your devices; there is no account to sign in to.')}</p>`;
  const details = `<dl><dt>${t("\u5730\u5740", "Address")}</dt><dd><code>${esc(base)}</code></dd><dt>${t("\u7248\u672C", "Version")}</dt><dd>${esc(s.version)}</dd><dt>${t("\u5B58\u50A8", "Storage")}</dt><dd>${s.storage === "r2" ? "R2" : "Durable Objects"}${t("\uFF0C\u4E0A\u9650 ", ", up to ")}${(s.quota / 1024 ** 3).toFixed(0)} GB</dd></dl>`;
  if (s.key === "missing" && claimOpen(env)) return page(req, t("\u8BBE\u7F6E Quiet \u540C\u6B65\u670D\u52A1\u5668", "Set up your Quiet sync server"), `${about}
<p>${t("\u90E8\u7F72\u597D\u4E86\uFF0C\u8FD8\u5DEE\u4E00\u6B65\uFF1A\u751F\u6210\u670D\u52A1\u5668\u7684\u94A5\u5319\u3002\u70B9\u4E0B\u9762\u7684\u6309\u94AE\uFF0C\u7136\u540E\u5728 Quiet \u91CC\u8FDE\u63A5\u3002", "It's deployed; one step left: make the server's key. Click the button, then connect in Quiet.")}</p>
<form method="post" action="/setup"><button class="btn" type="submit">${t("\u8BBE\u7F6E\u8FD9\u53F0\u670D\u52A1\u5668", "Set up this server")}</button></form>
<p class="muted">${t(`\u90E8\u7F72\u540E ${CLAIM_MINUTES} \u5206\u949F\u5185\u3001\u7B2C\u4E00\u4E2A\u70B9\u8FD9\u4E2A\u6309\u94AE\u7684\u4EBA\u62FF\u5230\u94A5\u5319\uFF0C\u6240\u4EE5\u73B0\u5728\u5C31\u70B9\u3002`, `The first person to click this within ${CLAIM_MINUTES} minutes of the deploy gets the key, so do it now.`)}</p>${details}`);
  if (s.key === "missing") return page(req, t("Quiet \u540C\u6B65\u670D\u52A1\u5668", "Quiet sync server"), `${about}
<p class="bad">${t("\u8FD9\u53F0\u670D\u52A1\u5668\u8FD8\u6CA1\u6709\u94A5\u5319\uFF0C\u7F51\u9875\u8BBE\u7F6E\u7684\u65F6\u95F4\uFF08\u90E8\u7F72\u540E\u4E00\u5C0F\u65F6\uFF09\u5DF2\u7ECF\u8FC7\u4E86\u3002", "This server has no key yet, and the time to set it up here (an hour after the deploy) has passed.")}</p>
<ol><li>${t("\u5728 Cloudflare \u6253\u5F00\u300CWorkers \u548C Pages \u203A quiet-sync \u203A \u8BBE\u7F6E \u203A \u53D8\u91CF\u548C\u673A\u5BC6\u300D\uFF0C\u6DFB\u52A0\u4E00\u4E2A\u673A\u5BC6 <code>QUIET_KEY</code>\uFF0C\u503C\u662F\u4EFB\u610F 16 \u4F4D\u4EE5\u4E0A\u7684\u5B57\u7B26\u4E32\uFF0C\u4FDD\u5B58\u3002", "In Cloudflare, open Workers & Pages \u203A quiet-sync \u203A Settings \u203A Variables and Secrets, add a secret <code>QUIET_KEY</code> with any 16 or more characters, and save.")}</li><li>${t("\u56DE\u5230\u8FD9\u9875\uFF0C\u5728\u4E0B\u9762\u586B\u540C\u4E00\u4E2A\u503C\u3002", "Come back here and enter the same value below.")}</li></ol>${keyForm(req)}${details}`);
  if (s.key === "weak") return page(req, t("Quiet \u540C\u6B65\u670D\u52A1\u5668", "Quiet sync server"), `${about}<p class="bad">${t(`\u673A\u5BC6 QUIET_KEY \u592A\u77ED\uFF0C\u81F3\u5C11\u8981 ${MIN_KEY} \u4E2A\u5B57\u7B26\uFF1A\u5728 Cloudflare \u91CC\u6539\u957F\u4E00\u70B9\u518D\u56DE\u6765\u3002`, `The secret QUIET_KEY is too short (${MIN_KEY}+ characters): make it longer in Cloudflare, then come back.`)}</p>${details}`);
  return page(req, t("Quiet \u540C\u6B65\u670D\u52A1\u5668", "Quiet sync server"), `${about}
<p><b>${t("\u8FDE\u63A5\u8BBE\u5907\uFF1A", "Connect a device:")}</b>${t("\u5728\u5DF2\u7ECF\u8FDE\u4E0A\u7684\u8BBE\u5907\u4E0A\u70B9\u300C\u8BBE\u7F6E \u203A \u540C\u6B65 \u203A \u6DFB\u52A0\u8BBE\u5907\u300D\uFF0C\u626B\u7801\u6216\u8005\u590D\u5236\u94FE\u63A5\u3002\u90E8\u7F72\u65F6\u81EA\u5DF1\u8BBE\u4E86 QUIET_KEY \u7684\uFF0C\u5728\u4E0B\u9762\u586B\u5B83\uFF0C\u5F97\u5230\u8FDE\u63A5\u94FE\u63A5\u3002", "on a device that's connected, choose Settings \u203A Sync \u203A Add Device and scan its code or copy its link. If you set QUIET_KEY when deploying, enter it below for a connection link.")}</p>${keyForm(req)}${details}
<p class="muted">${t(`\u6CA1\u6709\u5DF2\u8FDE\u63A5\u7684\u8BBE\u5907\u3001\u94FE\u63A5\u4E5F\u6CA1\u5B58\uFF1F\u5728\u7535\u8111\u4E0A\u7684 Quiet \u91CC\u6253\u5F00\u300C\u8BBE\u7F6E \u203A \u540C\u6B65 \u203A \u81EA\u5DF1\u7684\u670D\u52A1\u5668\u300D\uFF0C\u7C98\u8D34\u8FD9\u4E2A\u5730\u5740\uFF08<code>${esc(base)}</code>\uFF09\uFF0C\u70B9\u300C\u7528 Cloudflare \u627E\u56DE\u2026\u300D\uFF1A\u7528\u90E8\u7F72\u5B83\u7684 Cloudflare \u8D26\u53F7\u751F\u6210\u4E00\u628A\u65B0\u94A5\u5319\u5E76\u8FDE\u4E0A\u3002\u4E5F\u53EF\u4EE5\u5728 Cloudflare \u91CC\u8BBE\u4E00\u4E2A\u65B0\u7684 QUIET_KEY\uFF0C\u5E76\u5728 D1 \u6570\u636E\u5E93 quiet-sync \u4E0A\u6267\u884C <code>DELETE FROM selfhost WHERE k = 'key_hash'</code>\u3002`, `No device connected and no link kept? In Quiet on a computer, open Settings \u203A Sync \u203A Your own server, paste this address (<code>${esc(base)}</code>) and choose Find with Cloudflare\u2026: a new key is made with the Cloudflare account it runs on, and the computer connects. Or set a new QUIET_KEY in Cloudflare and run <code>DELETE FROM selfhost WHERE k = 'key_hash'</code> on the D1 database quiet-sync.`)}</p>`);
}
__name(home, "home");
function keyForm(req) {
  return `<form method="post" action="/link"><input name="key" type="password" autocomplete="off" placeholder="QUIET_KEY" required minlength="${MIN_KEY}" maxlength="200"><button class="btn" type="submit">${tr(req, "\u5F97\u5230\u8FDE\u63A5\u94FE\u63A5", "Get the connection link")}</button></form>`;
}
__name(keyForm, "keyForm");
async function claim(env, base, req) {
  await limitSignIn(env, clientIp(req));
  const t = /* @__PURE__ */ __name((z, e) => tr(req, z, e), "t");
  if ((await keyState(env)).state !== "missing" || !claimOpen(env)) return page(req, t("\u5DF2\u7ECF\u8BBE\u7F6E\u8FC7\u4E86", "Already set up"), `<h1>${t("\u5DF2\u7ECF\u8BBE\u7F6E\u8FC7\u4E86", "This server is set up already")}</h1><p>${t("\u94A5\u5319\u5DF2\u7ECF\u751F\u6210\u8FC7\uFF08\u6216\u8005\u7F51\u9875\u8BBE\u7F6E\u7684\u65F6\u95F4\u5DF2\u8FC7\uFF09\u3002\u5728\u5DF2\u7ECF\u8FDE\u4E0A\u7684\u8BBE\u5907\u4E0A\u70B9\u300C\u6DFB\u52A0\u8BBE\u5907\u300D\u8FDE\u63A5\u522B\u7684\u8BBE\u5907\u3002", "Its key was made already (or the time to set it up here has passed). Choose Add Device on a connected device to connect another.")}</p><p><a href="/">${t("\u8FD4\u56DE", "Back")}</a></p>`, 409);
  const key = newKey(), at = now();
  const r = await env.DB.prepare("INSERT OR IGNORE INTO selfhost (k, v) VALUES ('key_hash', ?)").bind(await sha256hex(key)).run();
  if (r.meta.changes !== 1) return page(req, t("\u5DF2\u7ECF\u8BBE\u7F6E\u8FC7\u4E86", "Already set up"), `<h1>${t("\u5DF2\u7ECF\u8BBE\u7F6E\u8FC7\u4E86", "This server is set up already")}</h1><p><a href="/">${t("\u8FD4\u56DE", "Back")}</a></p>`, 409);
  await env.DB.batch([
    env.DB.prepare("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_set_at', ?)").bind(String(at)),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'key', 'set up on its page', ?)").bind(OWNER, at)
  ]);
  return linkPage(req, base, key, true);
}
__name(claim, "claim");
async function linkFor(env, base, req) {
  await limitSignIn(env, clientIp(req));
  const key = String((await req.formData().catch(() => null))?.get("key") ?? "").trim();
  const k = await keyState(env);
  if (!key || key.length > 200 || !k.hash || !same(await sha256hex(key), k.hash)) return page(req, tr(req, "\u4E0D\u5BF9", "Not the key"), `<h1>${tr(req, "\u4E0D\u662F\u8FD9\u53F0\u670D\u52A1\u5668\u7684\u94A5\u5319", "That isn't this server's key")}</h1><p><a href="/">${tr(req, "\u8FD4\u56DE", "Back")}</a></p>`, 401);
  return linkPage(req, base, key, false);
}
__name(linkFor, "linkFor");
function pairPage(req) {
  const script = `var h=location.hash;if(/^#q[kp]_[a-z2-7]+$/.test(h)){var a=document.getElementById("open");a.href="quietmd://open?view=sync&connect="+encodeURIComponent(location.origin+"/pair"+h);a.parentNode.hidden=false;document.getElementById("copy").hidden=true}`;
  return page(req, tr(req, "\u8FDE\u63A5\u5230 Quiet", "Connect to Quiet"), `<h1>${tr(req, "\u5728 Quiet \u4E2D\u6253\u5F00\u8FD9\u4E2A\u94FE\u63A5", "Open this link in Quiet")}</h1>
<p hidden><a class="btn" id="open" href="#">${tr(req, "\u5728 Quiet \u4E2D\u6253\u5F00", "Open in Quiet")}</a></p>
<p class="muted">${tr(req, 'Quiet \u4F1A\u95EE\u300C\u8FDE\u63A5\u5230\u8FD9\u53F0\u670D\u52A1\u5668\uFF1F\u300D\uFF0C\u70B9\u300C\u8FDE\u63A5\u300D\u3002\u8FD8\u6CA1\u88C5 Quiet\uFF1F\u5230 <a href="https://quiet.md">quiet.md</a> \u4E0B\u8F7D\u3002', 'Quiet asks whether to connect to this server: choose Connect. No Quiet yet? Get it at <a href="https://quiet.md">quiet.md</a>.')}</p>
<p id="copy">${tr(req, "\u8FD9\u662F\u628A\u8BBE\u5907\u8FDE\u63A5\u5230 Quiet \u540C\u6B65\u670D\u52A1\u5668\u7684\u94FE\u63A5\u3002\u590D\u5236\u8FD9\u4E00\u9875\u7684\u5B8C\u6574\u5730\u5740\uFF08\u8FDE\u540C # \u540E\u9762\u7684\u90E8\u5206\uFF09\uFF0C\u7C98\u8D34\u5230 Quiet \u7684\u300C\u8BBE\u7F6E \u203A \u540C\u6B65 \u203A \u81EA\u5DF1\u7684\u670D\u52A1\u5668 \u203A \u8FDE\u63A5\u5DF2\u6709\u7684\u670D\u52A1\u5668\u300D\u3002", "This is a link to connect a device to a Quiet sync server. Copy this page's address (all of it, with the part after #) and paste it in Quiet: Settings \u203A Sync \u203A Your own server \u203A Connect to a server you have.")}</p>`, 200, script);
}
__name(pairPage, "pairPage");

// src/jobs.ts
import * as zlib from "node:zlib";

// src/zip.ts
var enc2 = new TextEncoder();
var MAX32 = 4294967295;
var Out = class {
  static {
    __name(this, "Out");
  }
  b;
  v;
  at = 0;
  constructor(n) {
    this.b = new Uint8Array(n);
    this.v = new DataView(this.b.buffer);
  }
  u16(x) {
    this.v.setUint16(this.at, x, true);
    this.at += 2;
    return this;
  }
  u32(x) {
    this.v.setUint32(this.at, x >>> 0, true);
    this.at += 4;
    return this;
  }
  u64(x) {
    this.v.setBigUint64(this.at, BigInt(x), true);
    this.at += 8;
    return this;
  }
  bytes(x) {
    this.b.set(x, this.at);
    this.at += x.length;
    return this;
  }
  done() {
    return this.b.subarray(0, this.at);
  }
};
function zoneOf(offset, cf) {
  if (typeof offset === "number" && Number.isInteger(offset) && Math.abs(offset) <= 14 * 60) return { offset };
  if (typeof cf === "string" && cf) try {
    new Intl.DateTimeFormat("en-US", { timeZone: cf });
    return { zone: cf };
  } catch {
  }
  return null;
}
__name(zoneOf, "zoneOf");
function wallClock(t, z) {
  if (!z) return t;
  if ("offset" in z) return t + z.offset * 6e4;
  try {
    const p = Object.fromEntries(new Intl.DateTimeFormat("en-US", { timeZone: z.zone, hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric" }).formatToParts(new Date(t)).map((x) => [x.type, x.value]));
    return Date.UTC(+p.year, +p.month - 1, +p.day, +p.hour, +p.minute, +p.second, (t % 1e3 + 1e3) % 1e3);
  } catch {
    return t;
  }
}
__name(wallClock, "wallClock");
function dos(ms) {
  const d = new Date(Math.max(ms, Date.UTC(1980, 0, 1)));
  const time = d.getUTCHours() << 11 | d.getUTCMinutes() << 5 | d.getUTCSeconds() >> 1;
  const date = d.getUTCFullYear() - 1980 << 9 | d.getUTCMonth() + 1 << 5 | d.getUTCDate();
  return [time, date];
}
__name(dos, "dos");
var FLAGS = 2056;
function localHeader(name, time) {
  const n = enc2.encode(name), [t, d] = dos(time);
  return new Out(30 + n.length).u32(67324752).u16(20).u16(FLAGS).u16(0).u16(t).u16(d).u32(0).u32(0).u32(0).u16(n.length).u16(0).bytes(n).done();
}
__name(localHeader, "localHeader");
function dataDescriptor(crc, size) {
  return new Out(16).u32(134695760).u32(crc).u32(size).u32(size).done();
}
__name(dataDescriptor, "dataDescriptor");
function centralHeader(name, time, crc, size, offset) {
  const n = enc2.encode(name), [t, d] = dos(time), z64 = offset >= MAX32;
  const o = new Out(46 + n.length + (z64 ? 12 : 0)).u32(33639248).u16(z64 ? 45 : 20).u16(z64 ? 45 : 20).u16(FLAGS).u16(0).u16(t).u16(d).u32(crc).u32(size).u32(size).u16(n.length).u16(z64 ? 12 : 0).u16(0).u16(0).u16(0).u32(0).u32(z64 ? MAX32 : offset).bytes(n);
  if (z64) o.u16(1).u16(8).u64(offset);
  return o.done();
}
__name(centralHeader, "centralHeader");
function end(count, start2, size) {
  const z64 = count >= 65535 || start2 >= MAX32 || size >= MAX32 || start2 + size >= MAX32;
  const o = new Out(22 + (z64 ? 56 + 20 : 0));
  if (z64) {
    const at = start2 + size;
    o.u32(101075792).u64(44).u16(45).u16(45).u32(0).u32(0).u64(count).u64(count).u64(size).u64(start2);
    o.u32(117853008).u32(0).u64(at).u32(1);
  }
  o.u32(101010256).u16(0).u16(0).u16(Math.min(count, 65535)).u16(Math.min(count, 65535)).u32(Math.min(size, MAX32)).u32(Math.min(start2, MAX32)).u16(0);
  return o.done();
}
__name(end, "end");
function component(name) {
  const s = name.replace(/[\/\\\0]/g, "_").replace(/^\.+$/, "_").trim();
  return s || "Untitled";
}
__name(component, "component");
function versionName(path, time) {
  const d = new Date(time).toISOString();
  const label = `${d.slice(0, 10)} ${d.slice(11, 13)}${d.slice(14, 16)}${d.slice(17, 19)}`;
  const slash = path.lastIndexOf("/");
  const dir = path.slice(0, slash + 1), file = path.slice(slash + 1);
  const dot = file.lastIndexOf(".");
  return dot > 0 ? `${dir}${file.slice(0, dot)} (${label})${file.slice(dot)}` : `${dir}${file} (${label})`;
}
__name(versionName, "versionName");

// src/jobs.ts
var DAY2 = 864e5;
var GRACE = 7 * DAY2;
var RELEASE_GRACE = 10 * 6e4;
var PART = 5 * 1024 * 1024;
var blobKey = /* @__PURE__ */ __name((user, sha) => `u/${user}/o/${sha}`, "blobKey");
function jobTables(sql) {
  sql.exec(`
    CREATE TABLE IF NOT EXISTS gc_todo (sha TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS gc_roots (sha TEXT PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS gc_hist (sha TEXT NOT NULL, lib TEXT NOT NULL, path TEXT NOT NULL, old INTEGER NOT NULL, PRIMARY KEY (sha, lib, path, old));
    CREATE TABLE IF NOT EXISTS gc_seen (sha TEXT NOT NULL, lib TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (sha, lib, path));
    CREATE TABLE IF NOT EXISTS gc_live (lib TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (lib, path));
    CREATE TABLE IF NOT EXISTS gc_expired (lib TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (lib, path));
    CREATE TABLE IF NOT EXISTS gc_libs (lib TEXT PRIMARY KEY, seq INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS gc_forget (lib TEXT NOT NULL, path TEXT NOT NULL, sha TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (lib, path, sha));
    CREATE TABLE IF NOT EXISTS ex_todo (id INTEGER PRIMARY KEY, a TEXT, b TEXT NOT NULL, prefix TEXT NOT NULL, hist INTEGER NOT NULL, time INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS ex_files (n INTEGER PRIMARY KEY, path TEXT NOT NULL, sha TEXT NOT NULL, size INTEGER NOT NULL, chunks TEXT,
      time INTEGER NOT NULL, crc INTEGER NOT NULL DEFAULT 0, off INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE IF NOT EXISTS ex_carry (i INTEGER PRIMARY KEY, bytes BLOB NOT NULL);`);
}
__name(jobTables, "jobTables");
var inList = /* @__PURE__ */ __name((n) => Array(n).fill("?").join(","), "inList");
async function migrating(env, user) {
  return !!await env.DB.prepare(`SELECT 1 FROM libraries l WHERE l.user_id = ? AND l.deleted_at IS NULL AND l.enc = 'none'
      AND EXISTS (SELECT 1 FROM library_keys k WHERE k.library_id = l.id AND k.created_at > ?)`).bind(user, Date.now() - 7 * DAY2).first();
}
__name(migrating, "migrating");
async function gc(a, user, s) {
  const env = a.x, t = Date.now();
  switch (s.phase) {
    case "start": {
      const release = !!a.get("release") || (a.get("release_due") ?? Infinity) <= t;
      const stuck = !release && a.used() + Math.max(1 << 20, a.quota() / 100) >= a.quota() && a.sql.exec("SELECT 1 FROM objects WHERE epoch IS NULL AND created < ? LIMIT 1", t - RELEASE_GRACE).toArray().length > 0 && !await migrating(env, user);
      const pending = stuck || release && !!a.get("release_pending");
      if (!release && !stuck && !a.get("dirty") && t - (a.get("gc_full") ?? 0) < GRACE) return finishGc(a, user, null);
      a.sql.exec(CLEAR_GC);
      const libs = (await env.DB.prepare("SELECT id FROM libraries WHERE user_id = ? ORDER BY id").bind(user).all()).results.map((r) => r.id);
      a.set("dirty", 0);
      a.set("release", 0);
      a.set("release_due", null);
      a.set("release_pending", 0);
      return { state: { phase: "thin", epoch: (a.get("gc_epoch") ?? 0) + 1, started: t, libs, i: 0, release: release || stuck, pending } };
    }
    case "thin": {
      const part = s.libs.slice(s.i, s.i + 6);
      for (const id of part) {
        const r = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).thin(id, user, s.started, s.started - KEEP_DELETED);
        if (r.head) a.sql.exec("INSERT OR IGNORE INTO gc_todo (sha) VALUES (?)", r.head);
        const recent = new Set(r.recent);
        for (const c of r.retained) a.sql.exec("INSERT OR IGNORE INTO gc_hist (sha, lib, path, old) VALUES (?, ?, '', ?)", c, id, recent.has(c) ? 0 : 1);
        a.sql.exec("INSERT OR REPLACE INTO gc_libs (lib, seq) VALUES (?, ?)", id, r.seq);
      }
      const i = s.i + part.length;
      return { state: i >= s.libs.length ? { ...s, i, phase: "mark", cur: 1 } : { ...s, i } };
    }
    case "mark": {
      let budget = 1200, empty = false;
      while (budget > 0 && !empty) {
        const rows = a.sql.exec("SELECT sha FROM gc_todo LIMIT 100").toArray();
        if (!rows.length) empty = true;
        for (const r of rows) {
          a.sql.exec("DELETE FROM gc_todo WHERE sha = ?", r.sha);
          budget -= mark(a, r.sha, s.epoch, s.cur);
        }
      }
      if (!empty) return { state: s };
      if (s.cur === 1) {
        a.sql.exec("INSERT OR IGNORE INTO gc_hist (sha, lib, path, old) SELECT sha, '', '', 0 FROM gc_roots; DELETE FROM gc_roots;");
        return { state: { ...s, cur: 0 } };
      }
      let hist = 1200;
      while (hist > 0) {
        const rows = a.sql.exec("SELECT sha, lib, path, old FROM gc_hist ORDER BY old LIMIT 100").toArray();
        if (!rows.length) break;
        for (const r of rows) {
          a.sql.exec("DELETE FROM gc_hist WHERE sha = ? AND lib = ? AND path = ? AND old = ?", r.sha, r.lib, r.path, r.old);
          hist -= markOld(a, r.sha, r.lib, r.path, s.epoch, r.old === 1);
        }
      }
      if (hist <= 0) return { state: s };
      a.set("history", a.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects WHERE created < ? AND NOT (epoch IS ? AND cur IS 1)", s.started, s.epoch).one().n);
      a.set("pending", a.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects WHERE created < ? AND (epoch IS NULL OR epoch != ?)", s.started, s.epoch).one().n);
      return { state: { ...s, phase: "sweep" } };
    }
    case "sweep": {
      const cutoff = s.started - GRACE;
      const released = s.release ? s.started - RELEASE_GRACE : cutoff, pending = s.pending ? 1 : 0;
      for (let k = 0; k < 5; k++) {
        const n = await a.exclusive(async () => {
          const rows = a.sql.exec("SELECT sha, kind, size, created, bytes IS NULL AS r2 FROM objects WHERE (epoch IS NULL OR epoch != ?) AND (created < ? OR ((epoch IS NOT NULL OR ?) AND created < ?)) LIMIT 1000", s.epoch, cutoff, pending, released).toArray();
          const keys2 = rows.filter((r) => r.kind === "blob" && r.r2).map((r) => blobKey(user, r.sha));
          if (keys2.length) {
            try {
              await env.OBJECTS.delete(keys2);
            } catch (e) {
              console.error(e);
              return -1;
            }
          }
          for (let i = 0; i < rows.length; i += 90) {
            const part = rows.slice(i, i + 90).map((r) => r.sha);
            a.sql.exec(`DELETE FROM objects WHERE sha IN (${inList(part.length)})`, ...part);
          }
          const freed = rows.reduce((n2, r) => n2 + (r.created < s.started ? r.size : 0), 0);
          if (freed) {
            a.set("history", Math.max(0, (a.get("history") ?? 0) - freed));
            a.set("pending", Math.max(0, (a.get("pending") ?? 0) - freed));
          }
          return rows.length;
        });
        if (n < 0) throw new Error("couldn't delete from R2");
        if (n < 1e3) {
          if (s.release && a.sql.exec("SELECT COUNT(*) AS n FROM objects WHERE (epoch IS NOT NULL AND epoch != ? AND created >= ?) OR (? AND epoch IS NULL AND created >= ? AND created < ?)", s.epoch, released, pending, released, s.started).one().n) {
            a.set("release_due", s.started + RELEASE_GRACE + 6e4);
            if (pending) a.set("release_pending", 1);
          }
          await forgetExpired(a, user);
          return finishGc(a, user, s);
        }
      }
      return { state: s };
    }
  }
  return finishGc(a, user, null);
}
__name(gc, "gc");
var CLEAR_GC = "DELETE FROM gc_todo; DELETE FROM gc_roots; DELETE FROM gc_hist; DELETE FROM gc_seen; DELETE FROM gc_live; DELETE FROM gc_expired; DELETE FROM gc_libs;";
var KEEP_DELETED = 30 * DAY2;
function markOld(a, sha, lib, path, epoch2, old) {
  const r = a.sql.exec("SELECT kind, bytes, epoch, cur FROM objects WHERE sha = ? AND state = 1", sha).toArray()[0];
  if (!r) return 1;
  if (r.kind === "tree") {
    if (old && r.epoch === epoch2 && r.cur === 1) return 1;
    if (a.sql.exec("SELECT 1 FROM gc_seen WHERE sha = ? AND lib = ? AND path = ?", sha, lib, path).toArray().length) return 1;
    a.sql.exec("INSERT INTO gc_seen (sha, lib, path) VALUES (?, ?, ?)", sha, lib, path);
  } else if (r.epoch === epoch2) return 1;
  const leaf = /* @__PURE__ */ __name((s) => a.sql.exec("UPDATE objects SET epoch = ?, cur = 0 WHERE sha = ? AND (epoch IS NULL OR epoch != ?)", epoch2, s, epoch2), "leaf");
  const push = /* @__PURE__ */ __name((s, p) => a.sql.exec("INSERT OR IGNORE INTO gc_hist (sha, lib, path, old) VALUES (?, ?, ?, ?)", s, lib, p, old ? 1 : 0), "push");
  leaf(sha);
  const b = r.bytes ? new Uint8Array(r.bytes) : null;
  try {
    if (b && isSealed(b)) {
      const refs = parseEnvelope(b).refs;
      for (const x of refs) push(x, "");
      return 1 + refs.length;
    }
    if (r.kind === "commit" && b) {
      push(decodeCommit(b).tree, "");
      return 2;
    }
    if (r.kind === "tree" && b) {
      const items = decodeTree(b);
      for (const it of items) {
        const p = path ? `${path}/${it.name}` : it.name;
        if (it.kind !== "dir" && lib) {
          if (!old) a.sql.exec("INSERT OR IGNORE INTO gc_live (lib, path) VALUES (?, ?)", lib, p);
          else if (!a.sql.exec("SELECT 1 FROM gc_live WHERE lib = ? AND path = ?", lib, p).toArray().length) {
            a.sql.exec("INSERT OR IGNORE INTO gc_expired (lib, path) VALUES (?, ?)", lib, p);
            continue;
          }
        }
        if (it.kind !== "dir" && lib && a.sql.exec("SELECT 1 FROM gc_forget WHERE lib = ? AND path = ? AND sha = ?", lib, p, it.sha).toArray().length) continue;
        const [s, k] = stored(it);
        if (k === "blob") leaf(s);
        else push(s, p);
        if (it.chunks) leaf(it.sha);
      }
      return 1 + items.length;
    }
    if (r.kind === "chunks" && b) {
      const c = decodeChunks(b);
      for (const x of c.chunks) leaf(x);
      return 1 + c.chunks.length;
    }
  } catch (e) {
    if (!(e instanceof BadObject)) throw e;
  }
  return 1;
}
__name(markOld, "markOld");
async function forgetExpired(a, user) {
  const rows = a.sql.exec("SELECT e.lib, e.path, l.seq FROM gc_expired e JOIN gc_libs l ON l.lib = e.lib ORDER BY e.lib").toArray();
  const by = /* @__PURE__ */ new Map();
  for (const r of rows) {
    const l = r.lib;
    if (!by.has(l)) by.set(l, []);
    by.get(l).push({ path: r.path, seq: r.seq });
  }
  for (const [lib, paths] of by) for (let i = 0; i < paths.length; i += 2e3) await a.x.LIBRARY.get(a.x.LIBRARY.idFromName(lib)).expire(lib, user, paths.slice(i, i + 2e3));
}
__name(forgetExpired, "forgetExpired");
function mark(a, sha, epoch2, cur) {
  const r = a.sql.exec("SELECT kind, bytes, epoch FROM objects WHERE sha = ? AND state = 1", sha).toArray()[0];
  if (!r || r.epoch === epoch2) return 1;
  a.sql.exec("UPDATE objects SET epoch = ?, cur = ? WHERE sha = ?", epoch2, cur, sha);
  const leaf = /* @__PURE__ */ __name((s) => a.sql.exec("UPDATE objects SET epoch = ?, cur = ? WHERE sha = ? AND (epoch IS NULL OR epoch != ?)", epoch2, cur, s, epoch2), "leaf");
  const push = /* @__PURE__ */ __name((s) => a.sql.exec("INSERT OR IGNORE INTO gc_todo (sha) VALUES (?)", s), "push");
  const b = r.bytes ? new Uint8Array(r.bytes) : null;
  try {
    if (b && isSealed(b)) {
      const refs = parseEnvelope(b).refs;
      for (const x of refs) push(x);
      return 1 + refs.length;
    }
    if (r.kind === "commit" && b) {
      push(decodeCommit(b).tree);
      return 2;
    }
    if (r.kind === "tree" && b) {
      const items = decodeTree(b);
      for (const it of items) {
        const [s, k] = stored(it);
        if (k === "blob") leaf(s);
        else push(s);
        if (it.chunks) leaf(it.sha);
      }
      return 1 + items.length;
    }
    if (r.kind === "chunks" && b) {
      const c = decodeChunks(b);
      for (const x of c.chunks) leaf(x);
      return 1 + c.chunks.length;
    }
  } catch (e) {
    if (!(e instanceof BadObject)) throw e;
  }
  return 1;
}
__name(mark, "mark");
async function finishGc(a, user, s) {
  const t = Date.now();
  if (s) {
    a.set("gc_epoch", s.epoch);
    a.set("gc_full", t);
    a.sql.exec(CLEAR_GC);
    a.sql.exec("DELETE FROM gc_forget WHERE at < ?", s.started - DAY2);
  }
  await a.x.DB.prepare("UPDATE users SET gc_at = ? WHERE id = ?").bind(t, user).run();
  const later = a.get("release_due");
  return { state: { phase: "start" }, due: a.get("release") ? t : later !== null && later > t ? later : t + DAY2 };
}
__name(finishGc, "finishGc");
var ExportFailed = class extends Error {
  static {
    __name(this, "ExportFailed");
  }
};
var sealedCommit = /* @__PURE__ */ __name((a, sha) => {
  const b = a.small(sha, "commit");
  return !!b && isSealed(b);
}, "sealedCommit");
var Carry = class {
  constructor(a) {
    this.a = a;
    for (const r of a.sql.exec("SELECT bytes FROM ex_carry ORDER BY i")) this.add(new Uint8Array(r.bytes));
  }
  a;
  static {
    __name(this, "Carry");
  }
  parts = [];
  length = 0;
  add(b) {
    if (b.length) {
      this.parts.push(b);
      this.length += b.length;
    }
  }
  take(n) {
    const out = new Uint8Array(n);
    let at = 0;
    while (at < n) {
      const p = this.parts[0], k = Math.min(p.length, n - at);
      out.set(p.subarray(0, k), at);
      at += k;
      if (k === p.length) this.parts.shift();
      else this.parts[0] = p.subarray(k);
    }
    this.length -= n;
    return out;
  }
  save() {
    const all2 = this.take(this.length);
    this.add(all2);
    this.a.sql.exec("DELETE FROM ex_carry");
    for (let i = 0; i * 1048576 < all2.length; i++) this.a.sql.exec("INSERT INTO ex_carry (i, bytes) VALUES (?, ?)", i, all2.slice(i * 1048576, (i + 1) * 1048576).buffer);
  }
};
function commitOf(a, sha) {
  const b = a.small(sha, "commit");
  if (!b) throw new ExportFailed(`commit ${sha} isn't stored`);
  return decodeCommit(b);
}
__name(commitOf, "commitOf");
function clearExport(a) {
  a.sql.exec("DELETE FROM ex_todo; DELETE FROM ex_files; DELETE FROM ex_carry;");
}
__name(clearExport, "clearExport");
async function exportJob(a, user, s) {
  try {
    return await exportStep(a, user, s);
  } catch (e) {
    if (!(e instanceof ExportFailed) || s.phase === "fail") throw e;
    console.error("export failed", e.message);
    return exportStep(a, user, { ...s, phase: "fail" });
  }
}
__name(exportJob, "exportJob");
async function exportStep(a, user, s) {
  const env = a.x;
  const todo = /* @__PURE__ */ __name((prev, tree, prefix, hist, time) => a.sql.exec("INSERT INTO ex_todo (a, b, prefix, hist, time) VALUES (?, ?, ?, ?, ?)", prev, tree, prefix, hist, time), "todo");
  switch (s.phase) {
    case "start": {
      clearExport(a);
      const rows = (await env.DB.prepare("SELECT id, name FROM libraries WHERE user_id = ? AND deleted_at IS NULL ORDER BY created_at, id").bind(user).all()).results;
      const used = /* @__PURE__ */ new Set();
      const libs = rows.map((r) => {
        const base = component(r.name);
        let name = base;
        for (let k = 2; used.has(name.toLowerCase()) || used.has(`${name} (history)`.toLowerCase()); k++) name = `${base} (${k})`;
        used.add(name.toLowerCase());
        used.add(`${name} (history)`.toLowerCase());
        return { id: r.id, name };
      });
      return { state: { ...s, phase: "libs", libs, li: 0 } };
    }
    case "libs": {
      const part = s.libs.slice(s.li, s.li + 10);
      for (const l of part) {
        const lib = env.LIBRARY.get(env.LIBRARY.idFromName(l.id));
        const commits = s.history ? await lib.commits(user) : [];
        const head = s.history ? commits[commits.length - 1]?.commit ?? null : (await lib.head()).commit;
        if (head && sealedCommit(a, head)) continue;
        if (head) {
          const c = commitOf(a, head);
          todo(null, c.tree, l.name, 0, c.time);
        }
        let prev = null;
        for (const x of commits) {
          if (sealedCommit(a, x.commit)) continue;
          const c = commitOf(a, x.commit);
          if (c.tree !== prev) todo(prev, c.tree, `${l.name} (history)`, 1, c.time);
          prev = c.tree;
        }
      }
      const li = s.li + part.length;
      return { state: { ...s, li, phase: li >= s.libs.length ? "plan" : "libs" } };
    }
    case "plan": {
      let budget = 800, empty = false;
      while (budget > 0) {
        const r = a.sql.exec("SELECT id, a, b, prefix, hist, time FROM ex_todo ORDER BY id LIMIT 1").toArray()[0];
        if (!r) {
          empty = true;
          break;
        }
        a.sql.exec("DELETE FROM ex_todo WHERE id = ?", r.id);
        let items, old;
        try {
          old = new Map((r.a ? a.tree(r.a) : []).map((i) => [i.name, i]));
          items = a.tree(r.b);
        } catch (e) {
          throw new ExportFailed(`tree: ${e.message}`);
        }
        for (const it of items) {
          const o = old.get(it.name);
          if (o && o.kind === it.kind && o.sha === it.sha && o.chunks === it.chunks) continue;
          const path = `${r.prefix}/${it.name}`;
          if (it.kind === "dir") todo(o?.kind === "dir" ? o.sha : null, it.sha, path, r.hist, r.time);
          else if (r.hist && !a.sql.exec("SELECT 1 FROM objects WHERE sha = ? AND state = 1", it.chunks ?? it.sha).toArray().length) continue;
          else a.sql.exec(
            "INSERT INTO ex_files (path, sha, size, chunks, time) VALUES (?, ?, ?, ?, ?)",
            r.hist ? versionName(path, wallClock(r.time, s.tz ?? null)) : path,
            it.sha,
            it.size ?? 0,
            it.chunks ?? null,
            r.time
          );
        }
        budget -= 1 + items.length;
      }
      if (!empty) return { state: s };
      const up = await env.OBJECTS.createMultipartUpload(s.key, { httpMetadata: { contentType: "application/zip" } });
      const first = a.sql.exec("SELECT MIN(n) AS n FROM ex_files").one().n ?? 0;
      return { state: { ...s, phase: "write", uploadId: up.uploadId, parts: [], pos: 0, n: first, off: -1, crc: 0 } };
    }
    case "write":
    case "cd": {
      const up = env.OBJECTS.resumeMultipartUpload(s.key, s.uploadId);
      const out = new Carry(a), st = { ...s, parts: [...s.parts] };
      const push = /* @__PURE__ */ __name((b) => {
        out.add(b);
        st.pos += b.length;
      }, "push");
      const flush = /* @__PURE__ */ __name(async (last) => {
        while (out.length >= PART) {
          const p = await up.uploadPart(st.parts.length + 1, out.take(PART));
          st.parts.push({ partNumber: p.partNumber, etag: p.etag });
        }
        if (last && (out.length > 0 || st.parts.length === 0)) {
          const p = await up.uploadPart(st.parts.length + 1, out.take(out.length));
          st.parts.push({ partNumber: p.partNumber, etag: p.etag });
        }
      }, "flush");
      if (st.phase === "write") {
        let reads = 0, bytes = 0;
        while (reads < 20 && bytes < PART) {
          const f = a.sql.exec("SELECT n, path, sha, size, chunks, time FROM ex_files WHERE n >= ? ORDER BY n LIMIT 1", st.n).toArray()[0];
          if (!f) {
            st.phase = "cd";
            st.cdStart = st.pos;
            st.cdN = 0;
            break;
          }
          if (st.off < 0) {
            a.sql.exec("UPDATE ex_files SET off = ? WHERE n = ?", st.pos, f.n);
            push(localHeader(f.path, wallClock(f.time, st.tz ?? null)));
            st.off = 0;
            st.crc = 0;
          }
          if (st.off < f.size) {
            const data = await readRange(a, user, f, st.off, Math.min(f.size - st.off, PART - bytes));
            reads++;
            st.crc = zlib.crc32(data, st.crc);
            push(data);
            st.off += data.length;
            bytes += data.length;
          }
          if (st.off >= f.size) {
            push(dataDescriptor(st.crc, f.size));
            a.sql.exec("UPDATE ex_files SET crc = ? WHERE n = ?", st.crc, f.n);
            st.n = f.n + 1;
            st.off = -1;
          }
          await flush(false);
        }
      }
      if (st.phase === "cd") {
        const rows = a.sql.exec("SELECT n, path, time, crc, size, off FROM ex_files WHERE n >= ? ORDER BY n LIMIT 2000", st.cdN).toArray();
        for (const r of rows) push(centralHeader(r.path, wallClock(r.time, st.tz ?? null), r.crc, r.size, r.off));
        if (rows.length) st.cdN = rows[rows.length - 1].n + 1;
        if (rows.length < 2e3) {
          const count = a.sql.exec("SELECT COUNT(*) AS n FROM ex_files").one().n;
          push(end(count, st.cdStart, st.pos - st.cdStart));
          await flush(true);
          await up.complete(st.parts);
          clearExport(a);
          const t = Date.now();
          await env.DB.batch([
            env.DB.prepare("UPDATE exports SET status = 'ready', ready_at = ?, expires_at = ?, bytes = ?, files = ? WHERE id = ? AND user_id = ? AND status = 'running'").bind(t, t + DAY2, st.pos, count, st.id, user),
            env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'export', ?, ?)").bind(user, st.history ? "history" : "latest", t)
          ]);
          return null;
        }
        await flush(false);
      }
      out.save();
      return { state: st };
    }
    case "fail": {
      if (s.uploadId) {
        try {
          await env.OBJECTS.resumeMultipartUpload(s.key, s.uploadId).abort();
        } catch {
        }
      }
      clearExport(a);
      await env.DB.prepare("UPDATE exports SET status = 'failed' WHERE id = ? AND user_id = ? AND status = 'running'").bind(s.id, user).run();
      return null;
    }
  }
  return null;
}
__name(exportStep, "exportStep");
async function readRange(a, user, f, off, want) {
  let key = blobKey(user, f.sha), at = off, len = want;
  const held = f.chunks ? null : a.small(f.sha, "blob");
  if (held) {
    const data2 = held.subarray(off, off + want);
    if (!data2.length) throw new ExportFailed(`${f.sha} is shorter than its tree says`);
    return data2;
  }
  if (f.chunks) {
    const b = a.small(f.chunks, "chunks");
    if (!b) throw new ExportFailed(`chunk list ${f.chunks} isn't stored`);
    const c = decodeChunks(b), cs = P.chunk_size, i = Math.floor(off / cs);
    if (i >= c.chunks.length) throw new ExportFailed(`chunk list ${f.chunks} is short`);
    at = off - i * cs;
    len = Math.min(want, (i === c.chunks.length - 1 ? f.size - i * cs : cs) - at);
    key = blobKey(user, c.chunks[i]);
  }
  const o = await a.x.OBJECTS.get(key, { range: { offset: at, length: len } });
  if (!o) throw new ExportFailed(`${key} isn't stored`);
  const data = new Uint8Array(await o.arrayBuffer());
  if (!data.length) throw new ExportFailed(`${key} is shorter than its tree says`);
  return data;
}
__name(readRange, "readRange");
async function dropLibrary(a, user, id) {
  const env = a.x;
  await env.LIBRARY.get(env.LIBRARY.idFromName(id)).purge(user);
  for (let k = 0; k < 4; k++) {
    const r = await env.DB.prepare("DELETE FROM file_versions WHERE rowid IN (SELECT rowid FROM file_versions WHERE library_id = ? LIMIT 5000)").bind(id).run();
    if ((r.meta.changes ?? 0) < 5e3) {
      await env.DB.prepare("DELETE FROM libraries WHERE id = ? AND user_id = ?").bind(id, user).run();
      return true;
    }
  }
  return false;
}
__name(dropLibrary, "dropLibrary");
async function drop(a, user, s) {
  const libs = [...s.libs];
  const now2 = s.now ?? [];
  for (let n = 0; libs.length && n < 4; n++) {
    const due2 = await a.x.DB.prepare("SELECT 1 FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL AND deleted_at < ?").bind(libs[0], user, now2.includes(libs[0]) ? Date.now() : Date.now() - 30 * DAY2).first();
    if (due2 && !await dropLibrary(a, user, libs[0])) return { state: { libs, now: now2 } };
    libs.shift();
  }
  if (libs.length) return { state: { libs, now: now2 } };
  await a.scheduleGc(user, 0, true, now2.length > 0);
  return null;
}
__name(drop, "drop");
async function purge(a, user, s) {
  const env = a.x;
  switch (s.phase) {
    case "start": {
      const ex = a.job("export");
      if (ex?.state.uploadId) {
        try {
          await env.OBJECTS.resumeMultipartUpload(ex.state.key, ex.state.uploadId).abort();
        } catch {
        }
      }
      for (const n of ["export", "gc", "drop"]) a.dropJob(n);
      clearExport(a);
      a.sql.exec("DELETE FROM gc_todo; DELETE FROM gc_roots;");
      return { state: { phase: "libraries" } };
    }
    case "libraries": {
      const libs = (await env.DB.prepare("SELECT id FROM libraries WHERE user_id = ? LIMIT 5").bind(user).all()).results;
      if (!libs.length) return { state: { phase: "r2", prefix: 0 } };
      for (const l of libs) await dropLibrary(a, user, l.id);
      return { state: s };
    }
    case "r2": {
      const prefixes = [`u/${user}/`, `exports/${user}/`];
      let p = s.prefix;
      for (let calls = 0; calls < 30 && p < prefixes.length; calls += 2) {
        const list = await env.OBJECTS.list({ prefix: prefixes[p], limit: 1e3 });
        if (!list.objects.length) {
          p++;
          continue;
        }
        await env.OBJECTS.delete(list.objects.map((o) => o.key));
      }
      return { state: p < prefixes.length ? { ...s, prefix: p } : { phase: "rows" } };
    }
    case "rows": {
      const t = Date.now();
      await env.DB.batch([
        env.DB.prepare("DELETE FROM exports WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM sessions WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM identities WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM apple_tokens WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM audit WHERE user_id = ?").bind(user),
        env.DB.prepare("DELETE FROM users WHERE id = ?").bind(user),
        // The only trace left: that this account id was deleted, and when.
        env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'account_deleted', '', ?)").bind(user, t)
      ]);
      return "gone";
    }
  }
  return { state: { phase: "start" } };
}
__name(purge, "purge");
var JOBS = { purge, drop, export: exportJob, gc };

// src/account.ts
var MAX_CHANGE_TREES = 400;
var MAX_CHANGES = 2e3;
var MAX_CHANGE_TREE_BYTES = 1024 * 1024;
var DAY3 = 864e5;
var GRACE2 = 7 * DAY3;
var BIG_REMOVAL = 8 * 1024 * 1024;
var INLINE_BLOB = 64 * 1024;
var Account = class extends DurableObject3 {
  static {
    __name(this, "Account");
  }
  sql;
  /** Set once the account's storage was wiped (deletion): nothing more happens here. */
  gone = false;
  running = false;
  gcKnown = false;
  constructor(ctx, env) {
    super(ctx, env);
    withObjects(env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS objects (
        sha TEXT PRIMARY KEY, kind TEXT NOT NULL, size INTEGER NOT NULL,
        state INTEGER NOT NULL,          -- 0 being uploaded, 1 stored
        bytes BLOB,                      -- trees, commits, chunk lists, and blobs up to INLINE_BLOB (the rest are in R2)
        created INTEGER NOT NULL);       -- written, or last confirmed present to a client
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v);
      CREATE TABLE IF NOT EXISTS jobs (name TEXT PRIMARY KEY, due INTEGER NOT NULL, state TEXT NOT NULL);`);
    const cols = new Set(this.sql.exec("PRAGMA table_info(objects)").toArray().map((r) => r.name));
    if (!cols.has("epoch")) this.sql.exec("ALTER TABLE objects ADD COLUMN epoch INTEGER; ALTER TABLE objects ADD COLUMN cur INTEGER;");
    this.sql.exec("CREATE INDEX IF NOT EXISTS objects_created ON objects(created)");
    jobTables(this.sql);
    pairTables(this.sql);
  }
  /** The bindings, for the jobs. */
  get x() {
    return this.env;
  }
  /** Runs `f` with no other call on this object interleaving. */
  exclusive(f) {
    return this.ctx.blockConcurrencyWhile(f);
  }
  get(k) {
    return this.sql.exec("SELECT v FROM meta WHERE k = ?", k).toArray()[0]?.v ?? null;
  }
  set(k, v) {
    this.sql.exec("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)", k, v);
  }
  quota() {
    return this.get("quota") ?? (selfhost(this.env) ? quota(this.env) : P.quota_bytes);
  }
  setQuota(bytes) {
    this.set("quota", bytes);
  }
  used() {
    return this.sql.exec("SELECT COALESCE(SUM(size), 0) AS n FROM objects").one().n;
  }
  /** `history`: bytes only older versions reach, as of the last garbage collection; the rest is `current`. */
  usage() {
    const used = this.used(), history2 = Math.min(used, this.get("history") ?? 0);
    return { current: used - history2, history: history2, quota: this.quota(), pending: Math.min(history2, this.get("pending") ?? 0) };
  }
  /**
   * Objects a client was just told are stored, or reused: their grace starts
   * again, so a collection running meanwhile can't remove what a commit is
   * about to point at.
   */
  touch(shas) {
    const t = Date.now();
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      this.sql.exec(`UPDATE objects SET created = ? WHERE created < ? AND sha IN (${part.map(() => "?").join(",")})`, t, t - DAY3, ...part);
    }
  }
  /** Which of `shas` aren't stored. */
  missing(shas) {
    const have = /* @__PURE__ */ new Set();
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha FROM objects WHERE state = 1 AND sha IN (${part.map(() => "?").join(",")})`, ...part)) have.add(r.sha);
    }
    this.touch([...have]);
    return shas.filter((s) => !have.has(s));
  }
  /** Room for a blob about to go to R2; false when the space is full. Stored already: true. `extra`: room past the quota
   * while a folder is being encrypted (`migratingRoom` in index.ts). */
  reserve(sha, size, extra = 0) {
    const row = this.sql.exec("SELECT state FROM objects WHERE sha = ?", sha).toArray()[0];
    if (row) {
      this.touch([sha]);
      return true;
    }
    if (this.used() + size > this.quota() + extra) return false;
    this.sql.exec("INSERT INTO objects (sha, kind, size, state, created) VALUES (?, 'blob', ?, 0, ?)", sha, size, Date.now());
    return true;
  }
  stored(sha) {
    this.sql.exec("UPDATE objects SET state = 1 WHERE sha = ?", sha);
  }
  release(sha) {
    this.sql.exec("DELETE FROM objects WHERE sha = ? AND state = 0", sha);
  }
  /** A tree, commit or chunk list, already checked against its id. False when the space is full. */
  putSmall(sha, kind, bytes, extra = 0) {
    if (this.sql.exec("SELECT 1 FROM objects WHERE sha = ? AND state = 1", sha).toArray().length) {
      this.touch([sha]);
      return true;
    }
    if (this.used() + bytes.byteLength > this.quota() + extra) return false;
    this.sql.exec("INSERT OR REPLACE INTO objects (sha, kind, size, state, bytes, created) VALUES (?, ?, ?, 1, ?, ?)", sha, kind, bytes.byteLength, bytes, Date.now());
    return true;
  }
  /**
   * Many objects at once (`/objects/upload`), all or none against the space:
   * small ones are stored here, blobs are reserved. Returns the blobs the
   * caller must now put in R2 and confirm with `storedMany`.
   */
  accept(objs, extra = 0) {
    const have = /* @__PURE__ */ new Map();
    for (let i = 0; i < objs.length; i += 90) {
      const part = objs.slice(i, i + 90).map((o) => o.sha);
      for (const r of this.sql.exec(`SELECT sha, state FROM objects WHERE sha IN (${part.map(() => "?").join(",")})`, ...part)) have.set(r.sha, r.state);
    }
    const fresh = objs.filter((o) => !have.has(o.sha));
    const adding = fresh.reduce((n, o) => n + o.size, 0);
    if (adding && this.used() + adding > this.quota() + extra) return { ok: false, put: [] };
    const t = Date.now();
    for (const o of fresh) {
      if (o.kind === "blob" && !o.bytes) this.sql.exec("INSERT INTO objects (sha, kind, size, state, created) VALUES (?, 'blob', ?, 0, ?)", o.sha, o.size, t);
      else this.sql.exec("INSERT INTO objects (sha, kind, size, state, bytes, created) VALUES (?, ?, ?, 1, ?, ?)", o.sha, o.kind, o.size, o.bytes, t);
    }
    for (const o of objs) if (o.kind === "blob" && o.bytes && have.get(o.sha) === 0) this.sql.exec("UPDATE objects SET state = 1, bytes = ? WHERE sha = ?", o.bytes, o.sha);
    this.touch([...have.keys()]);
    return { ok: true, put: objs.filter((o) => o.kind === "blob" && !o.bytes && have.get(o.sha) !== 1).map((o) => o.sha) };
  }
  storedMany(shas) {
    for (const s of shas) this.stored(s);
  }
  /** Small objects by id (those it has). */
  getSmall(shas) {
    const out = [];
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha, kind, bytes FROM objects WHERE state = 1 AND bytes IS NOT NULL AND sha IN (${part.map(() => "?").join(",")})`, ...part))
        out.push({ sha: r.sha, kind: r.kind, bytes: r.bytes });
    }
    return out;
  }
  /** How each id is stored: `small`, `blob`, or absent. */
  kinds(shas) {
    const out = {};
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha, kind FROM objects WHERE state = 1 AND sha IN (${part.map(() => "?").join(",")})`, ...part)) out[r.sha] = r.kind;
    }
    return out;
  }
  small(sha, kind) {
    const r = this.sql.exec("SELECT bytes FROM objects WHERE sha = ? AND kind = ? AND state = 1 AND bytes IS NOT NULL", sha, kind).toArray()[0];
    return r ? new Uint8Array(r.bytes) : null;
  }
  /**
   * The ids a stored object of an encrypted library names (its envelope's refs): `[]` for a leaf
   * (a blob, here or in R2), null when it isn't stored (cloud-e2ee.md §7).
   */
  refsOf(sha) {
    const r = this.sql.exec("SELECT bytes FROM objects WHERE sha = ? AND state = 1", sha).toArray()[0];
    if (!r) return null;
    if (!r.bytes) return [];
    const b = new Uint8Array(r.bytes);
    return isSealed(b) ? parseEnvelope(b).refs : [];
  }
  /** Whether commit `sha` is stored encrypted (cloud-e2ee.md). */
  sealedCommit(sha) {
    const b = this.small(sha, "commit");
    return !!b && isSealed(b);
  }
  /** Stored objects' sizes by id. */
  sizes(shas) {
    const out = {};
    for (let i = 0; i < shas.length; i += 90) {
      const part = shas.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT sha, size FROM objects WHERE state = 1 AND sha IN (${part.map(() => "?").join(",")})`, ...part)) out[r.sha] = r.size;
    }
    return out;
  }
  // The pairing mailbox (keys.ts): in the account, gone with it, never in D1.
  openPair(id, session) {
    return openPair(this.sql, id, session);
  }
  postPair(id, msg, session) {
    return postPair(this.sql, id, msg, session);
  }
  readPair(id, after) {
    return readPair(this.sql, id, after);
  }
  closePair(id, session) {
    closePair(this.sql, id, session);
  }
  listPairs() {
    return listPairs(this.sql);
  }
  /** A stored tree's items; throws when it isn't here. */
  tree(sha) {
    const b = this.small(sha, "tree");
    if (!b) throw new Missing(sha);
    return decodeTree(b);
  }
  /**
   * Whether a head may move from commit `expect` to commit `sha`: the commit
   * is here, its parent is `expect`, its format is one we read, and every
   * object it adds over its parent is stored. With the paths it changed and
   * how the tree's size and file count changed.
   */
  async verify(sha, expect, user) {
    if (user) this.remember(user);
    const fetchTree = /* @__PURE__ */ __name(async (t) => this.tree(t), "fetchTree");
    try {
      const cb = this.small(sha, "commit");
      if (!cb) return { ok: false, code: "missing_objects", message: "the commit isn't stored", missing: [sha] };
      if (isSealed(cb)) return this.verifySealed(sha, expect, user);
      const c = decodeCommit(cb);
      if (c.parent !== expect) return { ok: false, code: "bad_object", message: "the commit's parent isn't the expected head" };
      if (c.format > P.format) return { ok: false, code: "upgrade_required", message: "the folder's format is newer than the service's" };
      const pb = c.parent ? this.small(c.parent, "commit") : null;
      if (c.parent && !pb) return { ok: false, code: "bad_object", message: "the parent commit isn't stored" };
      const oldTree = pb ? decodeCommit(pb).tree : null;
      let need;
      try {
        need = await introduced(c.tree, oldTree, fetchTree);
      } catch (e) {
        if (e instanceof Missing) return { ok: false, code: "missing_objects", message: "a tree isn't stored", missing: [e.sha] };
        throw e;
      }
      const missing = this.missing([...new Set(need.map(([s]) => s))]);
      if (missing.length) return { ok: false, code: "missing_objects", message: `${missing.length} objects aren't stored`, missing: missing.slice(0, 100) };
      const all2 = [.../* @__PURE__ */ new Set([sha, ...need.map(([s]) => s)])];
      for (let i = 0; i < all2.length; i += 90) {
        const part = all2.slice(i, i + 90);
        this.sql.exec(`UPDATE objects SET epoch = 0 WHERE epoch IS NULL AND sha IN (${part.map(() => "?").join(",")})`, ...part);
      }
      const d = await diff(oldTree, c.tree, fetchTree);
      if (c.parent && user && this.get("history") === null) await this.scheduleGc(user, 10 * 6e4);
      const changes2 = d.map(([path, , after]) => ({ path, sha: after?.sha ?? null, size: after?.size ?? 0 }));
      let bytes = 0, files2 = 0;
      for (const [, before, after] of d) {
        bytes += (after?.size ?? 0) - (before?.size ?? 0);
        files2 += (after ? 1 : 0) - (before ? 1 : 0);
      }
      if (this.get("dirty") !== 1) this.set("dirty", 1);
      if (user && bytes < -BIG_REMOVAL) await this.scheduleGc(user, 10 * 6e4);
      return { ok: true, time: c.time, device_name: c.device_name, message: c.message, parent: c.parent, changes: changes2, bytes, files: files2 };
    } catch (e) {
      if (e instanceof BadObject) return { ok: false, code: "bad_object", message: e.message };
      throw e;
    }
  }
  /**
   * `verify` of each of `commits` in turn, each the next's parent, the first's `expect` (an encrypted
   * library's copied history, cloud-e2ee.md §8), in one call: one call a commit took about 90 ms
   * between the two Durable Objects, so a library of 700 commits went past the app's 60 s.
   * Their times (the service's), or the first one that doesn't pass.
   */
  async verifySealedChain(commits, expect, user) {
    if (user) this.remember(user);
    const times = [];
    let prev = expect;
    for (const c of commits) {
      const cb = this.small(c, "commit");
      if (!cb) return { ok: false, code: "missing_objects", message: "the commit isn't stored", missing: [c] };
      if (!isSealed(cb)) return { ok: false, code: "bad_object", message: "an encrypted library's commits are encrypted" };
      const v = await this.verifySealed(c, prev, user);
      if (!v.ok) return v;
      times.push(v.time);
      prev = c;
    }
    return { ok: true, times };
  }
  /**
   * `verify` for an encrypted library's commit, which can't be read: complete when everything it
   * reaches that `expect` doesn't is stored. No paths (the index of versions comes from the device),
   * the size by the new objects', the time the service's.
   */
  async verifySealed(sha, expect, user) {
    const { added, missing } = await introducedRefs(sha, expect, async (s) => this.refsOf(s));
    if (missing.length) return { ok: false, code: "missing_objects", message: `${missing.length} objects aren't stored`, missing: missing.slice(0, 100) };
    for (let i = 0; i < added.length; i += 90) {
      const part = added.slice(i, i + 90);
      this.sql.exec(`UPDATE objects SET epoch = 0 WHERE epoch IS NULL AND sha IN (${part.map(() => "?").join(",")})`, ...part);
    }
    let bytes = 0;
    for (let i = 0; i < added.length; i += 90) {
      const part = added.slice(i, i + 90);
      for (const r of this.sql.exec(`SELECT size FROM objects WHERE sha IN (${part.map(() => "?").join(",")})`, ...part)) bytes += r.size;
    }
    if (expect && user && this.get("history") === null) await this.scheduleGc(user, 10 * 6e4);
    if (this.get("dirty") !== 1) this.set("dirty", 1);
    return { ok: true, time: Date.now(), device_name: "", message: "", parent: expect, changes: [], bytes, files: 0, sealed: true };
  }
  /**
   * `/changes` of an encrypted library: no files to name, only `to`'s commit and the trees and
   * chunk lists it reaches that `from` doesn't (up to MAX_CHANGE_TREE_BYTES), then the device
   * compares the trees itself; small new blobs come with them as contents.
   */
  async changesSealed(from, to) {
    const { added } = await introducedRefs(to, from, async (s) => this.refsOf(s));
    const nodes = this.getSmall(added).filter((o) => o.kind !== "blob");
    nodes.sort((a, b) => a.sha === to ? -1 : b.sha === to ? 1 : a.bytes.byteLength - b.bytes.byteLength);
    const objects = [];
    let size = 0;
    for (const o of nodes) {
      if (o.sha !== to && size + o.bytes.byteLength > MAX_CHANGE_TREE_BYTES) continue;
      size += o.bytes.byteLength;
      objects.push(o);
    }
    const kinds = this.kinds(added);
    return { objects, blobs: added.filter((s) => kinds[s] === "blob") };
  }
  /**
   * The files that differ between commits `from` and `to` (null: an empty
   * library), for `/changes`, with `to`'s commit and the trees it has that
   * `from` hasn't (up to MAX_CHANGE_TREE_BYTES), so the device can build on
   * it without fetching them. `changes` null when one of the commits isn't
   * stored here, or the difference is past MAX_CHANGE_TREES / MAX_CHANGES:
   * the device then compares the trees itself, as it always could.
   */
  async changes(from, to) {
    const none2 = { changes: null, objects: [] };
    const commitOf2 = /* @__PURE__ */ __name((c) => c === null ? null : this.small(c, "commit") ?? void 0, "commitOf");
    const read = /* @__PURE__ */ new Map();
    const bytes = /* @__PURE__ */ new Map();
    const fetch2 = /* @__PURE__ */ __name(async (t) => {
      let items = read.get(t);
      if (items) return items;
      if (read.size >= MAX_CHANGE_TREES) throw new TooBig();
      const b = this.small(t, "tree");
      if (!b) throw new Missing(t);
      items = decodeTree(b);
      read.set(t, items);
      bytes.set(t, b);
      return items;
    }, "fetch");
    try {
      const ca = commitOf2(from), cb = commitOf2(to);
      if (ca === void 0 || cb === void 0) return none2;
      const a = ca ? decodeCommit(ca).tree : null, b = cb ? decodeCommit(cb).tree : null;
      const d = await diff(a, b, fetch2);
      if (d.length > MAX_CHANGES) return none2;
      const changes2 = d.map(([path, x, y]) => ({ path, before: x?.sha ?? null, sha: y?.sha ?? null, size: y?.size ?? 0, ...y?.chunks ? { chunks: y.chunks } : {} }));
      const objects = [];
      if (cb && to) {
        objects.push({ sha: to, kind: "commit", bytes: cb.slice().buffer });
        let size = cb.length;
        for (const [sha, kind] of b ? await introduced(b, a, fetch2) : []) {
          const t = bytes.get(sha);
          if (kind !== "tree" || !t || size + t.length > MAX_CHANGE_TREE_BYTES) continue;
          size += t.length;
          objects.push({ sha, kind, bytes: t.slice().buffer });
        }
      }
      return { changes: changes2, objects };
    } catch (e) {
      if (e instanceof TooBig || e instanceof Missing || e instanceof BadObject) return none2;
      throw e;
    }
  }
  /**
   * The commit a restore writes: `target`'s tree on top of `parent`. `sha`
   * null when the head already has that tree. A few hundred bytes, stored
   * even on a full account so a restore always works.
   */
  async restoreCommit(target, parent, device, deviceName) {
    const tb = this.small(target, "commit");
    if (!tb) return { ok: false, code: "not_found", message: "that version isn't stored" };
    if (isSealed(tb)) return { ok: false, code: "bad_object", message: "an encrypted library is restored by a device" };
    try {
      const t = decodeCommit(tb);
      if (parent) {
        const pb = this.small(parent, "commit");
        if (pb && decodeCommit(pb).tree === t.tree) return { ok: true, sha: null };
      }
      const bytes = encodeCommit({ v: OBJECT_VERSION, tree: t.tree, parent, device, device_name: deviceName, time: Date.now(), message: `Restored the version of ${new Date(t.time).toISOString()}`, enc: t.enc, format: t.format, app: "quiet-cloud" });
      const sha = await objectSha("commit", bytes);
      this.sql.exec("INSERT OR IGNORE INTO objects (sha, kind, size, state, bytes, created) VALUES (?, 'commit', ?, 1, ?, ?)", sha, bytes.length, bytes, Date.now());
      this.touch([t.tree]);
      return { ok: true, sha };
    } catch (e) {
      if (e instanceof BadObject) return { ok: false, code: "bad_object", message: e.message };
      throw e;
    }
  }
  /**
   * A token bucket per account: holds `capacity`, refills `capacity` every
   * `periodMs`. False when `name` is spent for now. Kept in memory and written to `meta` at most
   * once a minute: every request takes from one, and a row per request was the most a commit
   * wrote (history-and-sync.md §1.3). An object put away after a quiet spell picks up the
   * written state, so a restart gives back at most a minute's worth.
   */
  take(name, cost, capacity, periodMs) {
    const t = Date.now();
    let b = this.buckets.get(name);
    if (!b) {
      const [tokens, at] = this.get(`bucket:${name}`)?.split(":").map(Number) ?? [capacity, t];
      b = { tokens, at, saved: t };
      this.buckets.set(name, b);
    }
    b.tokens = Math.min(capacity, b.tokens + (t - b.at) / periodMs * capacity);
    b.at = t;
    const ok = b.tokens >= cost;
    if (ok) b.tokens -= cost;
    if (t - b.saved >= 6e4) {
      this.set(`bucket:${name}`, `${b.tokens}:${t}`);
      b.saved = t;
    }
    return ok;
  }
  buckets = /* @__PURE__ */ new Map();
  // ---- Jobs: one alarm, several kinds of work, one step per alarm. ----
  /** The account's user id (a Durable Object doesn't know its own name), and its daily collection booked. */
  remember(user) {
    if (this.gone) return;
    if (this.get("user") === null) this.set("user", user);
    if (!this.gcKnown) {
      this.gcKnown = true;
      if (!this.job("gc")) {
        this.putJob("gc", Date.now() + DAY3, { phase: "start" });
        void this.schedule();
      }
    }
  }
  job(name) {
    const r = this.sql.exec("SELECT due, state FROM jobs WHERE name = ?", name).toArray()[0];
    return r ? { due: r.due, state: JSON.parse(r.state) } : null;
  }
  putJob(name, due2, state) {
    this.sql.exec("INSERT OR REPLACE INTO jobs (name, due, state) VALUES (?, ?, ?)", name, due2, JSON.stringify(state));
  }
  dropJob(name) {
    this.sql.exec("DELETE FROM jobs WHERE name = ?", name);
  }
  jobs() {
    return this.gone ? [] : this.sql.exec("SELECT name, due, state FROM jobs").toArray().map((r) => ({ name: r.name, due: r.due, state: JSON.parse(r.state) }));
  }
  async schedule() {
    if (this.gone) return;
    const r = this.sql.exec("SELECT MIN(due) AS due FROM jobs").one().due;
    if (r === null) await this.ctx.storage.deleteAlarm();
    else {
      const at = Math.max(r, Date.now());
      if (await this.ctx.storage.getAlarm() !== at || r < Date.now()) await this.ctx.storage.setAlarm(at);
    }
  }
  /**
   * Garbage collection soon (after a library was removed for good) or at the next daily run.
   * `release`: what the person let go of (history cleared, a folder deleted for good) goes now,
   * not after the week's grace: objects once reached and reached no more are removed as soon as
   * they are found. A run under way already does it next, right after.
   * `pending`: what no commit ever reached (未完成的上传: an upload cut short, a first upload that never finished)
   * goes too, once 10 minutes old, rather than after the week: a folder deleted, or the person asking to clear it.
   */
  async scheduleGc(user, delayMs = 0, dirty = false, release = false, pending = false) {
    if (this.gone) return;
    this.remember(user);
    if (dirty || release || pending) this.set("dirty", 1);
    if (release || pending) this.set("release", 1);
    if (pending) this.set("release_pending", 1);
    const j = this.job("gc");
    const due2 = Date.now() + delayMs;
    if (!j) this.putJob("gc", due2, { phase: "start" });
    else if (j.state.phase === "start" && j.due > due2) this.putJob("gc", due2, j.state);
    await this.schedule();
  }
  /**
   * The space said no to an upload: a collection soon (at most hourly), which lets go of 未完成的上传 if they are what
   * fills it (jobs.ts, `stuck`) — so an account a cut-short upload filled frees itself as soon as anything tries again.
   */
  async refused(user) {
    if (this.gone) return;
    const t = Date.now();
    if (t - (this.get("refused_at") ?? 0) < 36e5) return;
    this.set("refused_at", t);
    await this.scheduleGc(user, 0, true);
  }
  /** Versions of files in library `lib` whose history was cleared by file: collections pass over them in older commits. */
  forget(lib, entries) {
    if (this.gone) return;
    const t = Date.now();
    for (const e of entries) this.sql.exec("INSERT OR REPLACE INTO gc_forget (lib, path, sha, at) VALUES (?, ?, ?, ?)", lib, e.path, e.sha, t);
  }
  /** Deleting the account (§5.5): everything else stops; idempotent. */
  async startPurge(user) {
    if (this.gone) return;
    this.remember(user);
    if (!this.job("purge")) this.putJob("purge", Date.now(), { phase: "start" });
    await this.schedule();
  }
  /** An export (§5.5) into `exports/<user>/<id>.zip`, its times read in `tz`; false while one is running or the account is being deleted. */
  async startExport(user, id, history2, tz = null) {
    if (this.gone) return false;
    this.remember(user);
    if (this.job("purge") || this.job("export")) return false;
    this.putJob("export", Date.now(), { phase: "start", id, history: history2, tz, key: `exports/${user}/${id}.zip` });
    await this.schedule();
    return true;
  }
  /** Libraries deleted more than 30 days ago, to remove for good; `now`: deleted for good by the person, at once. */
  async dropLibraries(user, ids, now2 = false) {
    if (this.gone) return;
    this.remember(user);
    if (this.job("purge")) return;
    const j = this.job("drop");
    const libs = [.../* @__PURE__ */ new Set([...j?.state.libs ?? [], ...ids])];
    const at = [.../* @__PURE__ */ new Set([...j?.state.now ?? [], ...now2 ? ids : []])];
    this.putJob("drop", Date.now(), { libs, now: at });
    await this.schedule();
  }
  async alarm() {
    if (this.gone) return;
    if (this.running) {
      await this.ctx.storage.setAlarm(Date.now() + 1e3);
      return;
    }
    const user = this.get("user");
    if (!user) return;
    this.running = true;
    try {
      const t = Date.now();
      const due2 = new Map(this.sql.exec("SELECT name, due, state FROM jobs WHERE due <= ?", t).toArray().map((r) => [r.name, JSON.parse(r.state)]));
      const name = Object.keys(JOBS).find((n) => due2.has(n));
      if (name) {
        const state = due2.get(name);
        let next;
        try {
          next = await JOBS[name](this, user, state);
        } catch (e) {
          console.error(`job ${name}`, e);
          if (this.gone) return;
          const errors = (state.errors ?? 0) + 1;
          next = errors >= 8 && name === "export" ? await JOBS.export(this, user, { ...state, phase: "fail" }) : { state: { ...state, errors }, due: t + Math.min(36e5, 15e3 * 2 ** errors) };
        }
        if (this.gone) return;
        if (next === "gone") {
          await this.wipe();
          return;
        }
        if (next === null) this.dropJob(name);
        else this.putJob(name, next.due ?? Date.now(), next.state);
      }
    } finally {
      this.running = false;
    }
    await this.schedule();
  }
  /** The last step of deleting the account: this object's own storage. */
  async wipe() {
    this.gone = true;
    await this.ctx.storage.deleteAlarm();
    await this.ctx.storage.deleteAll();
  }
  /** For tests: rows in a table of this object. */
  count(table) {
    return this.gone ? 0 : this.sql.exec(`SELECT COUNT(*) AS n FROM ${table.replace(/\W/g, "")}`).one().n;
  }
};
var Missing = class extends Error {
  constructor(sha) {
    super(sha);
    this.sha = sha;
  }
  sha;
  static {
    __name(this, "Missing");
  }
};
var TooBig = class extends Error {
  static {
    __name(this, "TooBig");
  }
};

// src/pull.ts
async function pull(env, user, account2, head, from, to, budget, extra = {}) {
  const target = to === void 0 ? head.commit : to;
  const sealed = target !== null && from !== target ? await account2.sealedCommit(target) : false;
  if (sealed) return pullSealed(env, user, account2, head, from, target, budget, extra);
  const got = from === target ? { changes: [], objects: [] } : await account2.changes(from, target);
  const list = got.changes;
  const out = got.objects.map((o) => [o.sha, o.kind, new Uint8Array(o.bytes)]);
  if (list) {
    const want = /* @__PURE__ */ new Map();
    for (const c of list) if (c.sha && !c.chunks && c.size <= budget) want.set(c.sha, c.size);
    let size = 0, reads = 0;
    const held = new Map((await account2.getSmall([...want.keys()].filter((s) => want.get(s) <= INLINE_BLOB))).map((o) => [o.sha, new Uint8Array(o.bytes)]));
    for (const [sha, n] of [...want].sort((a, b) => a[1] - b[1])) {
      if (size + n > budget) break;
      const h = held.get(sha);
      if (h) {
        size += h.length;
        out.push([sha, "blob", h]);
        continue;
      }
      if (++reads > 32) break;
      const o = await env.OBJECTS.get(blobKey(user, sha));
      if (!o) continue;
      const b = new Uint8Array(await o.arrayBuffer());
      size += b.length;
      out.push([sha, "blob", b]);
    }
  }
  const answer = { head, to: target, changes: list };
  return encodeFramed({ ...answer, ...extra }, out);
}
__name(pull, "pull");
async function pullSealed(env, user, account2, head, from, to, budget, extra) {
  const got = await account2.changesSealed(from, to);
  const out = got.objects.map((o) => [o.sha, o.kind, new Uint8Array(o.bytes)]);
  const held = new Map((await account2.getSmall(got.blobs)).map((o) => [o.sha, new Uint8Array(o.bytes)]));
  let size = 0, reads = 0;
  const sized = await account2.sizes(got.blobs);
  for (const sha of [...got.blobs].sort((a, b) => (sized[a] ?? 0) - (sized[b] ?? 0))) {
    const n = sized[sha] ?? 0;
    if (size + n > budget) break;
    const h = held.get(sha);
    if (h) {
      size += h.length;
      out.push([sha, "blob", h]);
      continue;
    }
    if (++reads > 32) break;
    const o = await env.OBJECTS.get(blobKey(user, sha));
    if (!o) continue;
    const b = new Uint8Array(await o.arrayBuffer());
    size += b.length;
    out.push([sha, "blob", b]);
  }
  const answer = { head, to, changes: null };
  return encodeFramed({ ...answer, ...extra }, out);
}
__name(pullSealed, "pullSealed");

// src/ops.ts
var DAY4 = 864e5;
var UNDELETE_DAYS = 30;
var EXPORTS_PER_DAY = 5;
function library(r) {
  const out = { id: r.id, name: r.name, format: r.format, head: r.head ?? null, created: r.created_at, updated: r.updated_at, bytes: r.bytes ?? 0, files: r.files ?? 0 };
  if (r.enc && r.enc !== "none") Object.assign(out, { enc: r.enc, meta: r.meta ?? null, plaintext_purged: r.plaintext_purged_at ?? null });
  return out;
}
__name(library, "library");
var account = /* @__PURE__ */ __name((env, user) => env.ACCOUNT.get(env.ACCOUNT.idFromName(user)), "account");
async function me(env, user) {
  const u = await env.DB.prepare("SELECT id, email, name, picture, plan FROM users WHERE id = ? AND deleted_at IS NULL").bind(user).first();
  if (!u) fail("not_found", "no such account");
  return {
    user: { id: u.id, email: u.email, name: u.name, picture: u.picture ?? null, plan: u.plan },
    usage: await account(env, user).usage(),
    limits: { max_file_bytes: P.max_file_bytes, max_files_per_library: P.max_files_per_library, upload_bytes_per_hour: P.upload_bytes_per_hour },
    sign_ins: await signInsOf(env, user)
  };
}
__name(me, "me");
async function libraries(env, user) {
  const rows = await env.DB.prepare("SELECT * FROM libraries WHERE user_id = ? AND deleted_at IS NULL ORDER BY created_at").bind(user).all();
  return rows.results.map(library);
}
__name(libraries, "libraries");
async function deletedLibraries(env, user) {
  const rows = await env.DB.prepare("SELECT * FROM libraries WHERE user_id = ? AND deleted_at IS NOT NULL AND deleted_at > ? ORDER BY deleted_at DESC").bind(user, now() - UNDELETE_DAYS * DAY4).all();
  return rows.results.map((r) => ({ ...library(r), deleted: r.deleted_at, purge_at: r.deleted_at + UNDELETE_DAYS * DAY4 }));
}
__name(deletedLibraries, "deletedLibraries");
async function deleteLibrary(env, user, id) {
  const r = await env.DB.prepare("UPDATE libraries SET deleted_at = ? WHERE id = ? AND user_id = ? AND deleted_at IS NULL").bind(now(), id, user).run();
  if (!r.meta.changes) fail("not_found", "no such library");
  await releasePending(env, user);
}
__name(deleteLibrary, "deleteLibrary");
async function releasePending(env, user) {
  if (!await migrating(env, user)) await account(env, user).scheduleGc(user, 0, true, true, true);
}
__name(releasePending, "releasePending");
async function clearPending(env, user) {
  await env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'clear_pending', '', ?)").bind(user, now()).run();
  await account(env, user).scheduleGc(user, 0, true, true, true);
  return space(env, user);
}
__name(clearPending, "clearPending");
async function undeleteLibrary(env, user, id) {
  const row = await env.DB.prepare("SELECT * FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL AND deleted_at > ?").bind(id, user, now() - UNDELETE_DAYS * DAY4).first();
  if (!row) fail("not_found", "no deleted library with that id in the last 30 days");
  await env.DB.prepare("UPDATE libraries SET deleted_at = NULL WHERE id = ? AND user_id = ?").bind(id, user).run();
  return library(row);
}
__name(undeleteLibrary, "undeleteLibrary");
async function librarySpace(env, user, l) {
  const f = await env.LIBRARY.get(env.LIBRARY.idFromName(l.id)).space(l.id, user, l.deleted_at !== null);
  return { id: l.id, name: l.name, deleted: l.deleted_at ?? null, ...f };
}
__name(librarySpace, "librarySpace");
async function space(env, user) {
  const rows = (await env.DB.prepare("SELECT id, name, deleted_at FROM libraries WHERE user_id = ? AND (deleted_at IS NULL OR deleted_at > ?) ORDER BY created_at").bind(user, now() - UNDELETE_DAYS * DAY4).all()).results;
  const all2 = [];
  for (const l of rows) all2.push(await librarySpace(env, user, l));
  return { usage: await account(env, user).usage(), libraries: all2.filter((l) => l.deleted === null), deleted: all2.filter((l) => l.deleted !== null) };
}
__name(space, "space");
async function spaceFiles(env, user, id, q) {
  const pick = /* @__PURE__ */ __name((k) => q.get(k), "pick");
  return env.LIBRARY.get(env.LIBRARY.idFromName(id)).files(id, user, { view: pick("view"), type: pick("type"), sort: pick("sort"), offset: pick("offset"), limit: pick("limit") });
}
__name(spaceFiles, "spaceFiles");
var CLEAR_PATHS = 1e3;
async function clearHistory(env, user, id, b = {}) {
  const db = env.DB;
  const audit = /* @__PURE__ */ __name((detail) => db.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'clear_history', ?, ?)").bind(user, detail, now()), "audit");
  if (typeof b !== "object" || b === null || b.paths !== void 0 && !Array.isArray(b.paths) || b.deleted !== void 0 && typeof b.deleted !== "boolean" || b.internal !== void 0 && typeof b.internal !== "boolean") fail("bad_request", "paths, deleted, internal or before");
  const byFile = Array.isArray(b.paths) || b.deleted === true || b.internal === true;
  if (byFile && b.before !== void 0) fail("bad_request", "before, or by file: not both");
  if (byFile) {
    const paths = Array.isArray(b.paths) ? b.paths : [];
    if (paths.length > CLEAR_PATHS || !paths.every((p) => typeof p === "string" && p.length > 0 && p.length <= 4096)) fail("bad_request", `paths: up to ${CLEAR_PATHS}`);
    const forget = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).clearFiles(id, user, { paths, deleted: b.deleted === true, internal: b.internal === true });
    const acct = account(env, user);
    for (let i = 0; i < forget.length; i += 5e3) await acct.forget(id, forget.slice(i, i + 5e3));
    await audit(`${id} files`).run();
    await acct.scheduleGc(user, 0, true, true);
    return space(env, user);
  }
  if (b.before !== void 0 && !(typeof b.before === "number" && Number.isFinite(b.before))) fail("bad_request", "before");
  const lib = await env.LIBRARY.get(env.LIBRARY.idFromName(id)).clearHistory(id, user, b.before);
  if (lib.head && lib.removed.length) await audit(b.before === void 0 ? id : `${id} before ${b.before}`).run();
  await account(env, user).scheduleGc(user, 0, true, true);
  return space(env, user);
}
__name(clearHistory, "clearHistory");
async function purgeLibrary(env, user, id) {
  const row = await env.DB.prepare("SELECT 1 FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NOT NULL").bind(id, user).first();
  if (!row) fail("not_found", "no folder removed from the cloud with that id");
  await account(env, user).dropLibraries(user, [id], true);
  await releasePending(env, user);
  return space(env, user);
}
__name(purgeLibrary, "purgeLibrary");
async function deleteAccount(env, user, confirm) {
  const u = await env.DB.prepare("SELECT email FROM users WHERE id = ? AND deleted_at IS NULL").bind(user).first();
  if (!u) fail("not_found", "no such account");
  if (typeof confirm !== "string" || confirm.trim().toLowerCase() !== u.email.toLowerCase()) fail("bad_request", "type the account's email to confirm");
  const t = now();
  await env.DB.batch([
    env.DB.prepare("UPDATE users SET deleted_at = ? WHERE id = ?").bind(t, user),
    env.DB.prepare("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL").bind(t, user)
  ]);
  await revoke(env, user);
  await account(env, user).startPurge(user);
}
__name(deleteAccount, "deleteAccount");
var sessionId = /* @__PURE__ */ __name((hash) => hash.slice(0, 16), "sessionId");
async function sessionsOf(env, user, current) {
  const rows = await env.DB.prepare("SELECT token_hash, kind, device_name, platform, app_version, created_at, last_seen FROM sessions WHERE user_id = ? AND revoked_at IS NULL AND expires_at > ? ORDER BY last_seen DESC LIMIT 200").bind(user, now()).all();
  return rows.results.map((r) => ({ id: sessionId(r.token_hash), kind: r.kind, device_name: r.device_name, platform: r.platform, app_version: r.app_version, created: r.created_at, last_seen: r.last_seen, current: r.token_hash === current }));
}
__name(sessionsOf, "sessionsOf");
async function revokeSessions(env, user, id, current = null) {
  if (id !== null && !/^[0-9a-f]{16}$/.test(id)) fail("not_found", "no such session");
  const which = id === null ? "" : " AND substr(token_hash, 1, 16) = ?";
  const args = id === null ? [user] : [user, id];
  const rows = (await env.DB.prepare(`SELECT token_hash FROM sessions WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(...args).all()).results;
  if (id !== null && !rows.length) fail("not_found", "no such session");
  const t = now();
  await env.DB.batch([
    env.DB.prepare(`UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(t, ...args),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'sessions_revoked', ?, ?)").bind(user, id === null ? `all ${rows.length}` : "one", t)
  ]);
  await closeFeeds(env, user, rows.map((r) => sessionId(r.token_hash)));
  return { revoked: rows.length, current: current !== null && rows.some((r) => r.token_hash === current) };
}
__name(revokeSessions, "revokeSessions");
async function revokeDevice(env, user, device, current = null) {
  if (!/^[A-Za-z0-9-]{8,80}$/.test(device)) fail("bad_request", "device: its id on the device list");
  const which = " AND device_id != '' AND (device_id = ? OR device_id LIKE ? || '-%' OR ? LIKE device_id || '-%')";
  const rows = (await env.DB.prepare(`SELECT token_hash FROM sessions WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(user, device, device, device).all()).results;
  if (current !== null && rows.some((r) => r.token_hash === current)) fail("bad_request", "that is this device");
  if (!rows.length) return { revoked: 0, current: false };
  const t = now();
  await env.DB.batch([
    env.DB.prepare(`UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL${which}`).bind(t, user, device, device, device),
    env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'sessions_revoked', ?, ?)").bind(user, `device ${rows.length}`, t)
  ]);
  await closeFeeds(env, user, rows.map((r) => sessionId(r.token_hash)));
  return { revoked: rows.length, current: false };
}
__name(revokeDevice, "revokeDevice");
async function closeFeeds(env, user, ids) {
  if (!ids.length) return;
  const libs = (await env.DB.prepare("SELECT id FROM libraries WHERE user_id = ? AND deleted_at IS NULL").bind(user).all()).results;
  await Promise.all(libs.map((l) => env.LIBRARY.get(env.LIBRARY.idFromName(l.id)).signedOut(ids).catch(() => {
  })));
}
__name(closeFeeds, "closeFeeds");
function exportBody(r, url = null) {
  return { id: r.id, status: r.status, history: !!r.history, created: r.created_at, ready: r.ready_at ?? null, expires: r.expires_at ?? null, bytes: r.bytes, files: r.files, url };
}
__name(exportBody, "exportBody");
async function startExport(env, user, history2, tz = null) {
  const t = now();
  const running = await env.DB.prepare("SELECT * FROM exports WHERE user_id = ? AND status = 'running'").bind(user).first();
  if (running) return exportBody(running);
  const n = await env.DB.prepare("SELECT COUNT(*) AS n FROM exports WHERE user_id = ? AND created_at > ?").bind(user, t - DAY4).first();
  if ((n?.n ?? 0) >= EXPORTS_PER_DAY) fail("rate_limited", `at most ${EXPORTS_PER_DAY} exports a day`, { retry_after: 3600 });
  const id = newId("x_");
  const row = { id, user_id: user, status: "running", history: history2 ? 1 : 0, r2_key: `exports/${user}/${id}.zip`, bytes: 0, files: 0, created_at: t };
  await env.DB.prepare("INSERT INTO exports (id, user_id, status, history, r2_key, created_at) VALUES (?, ?, 'running', ?, ?, ?)").bind(id, user, row.history, row.r2_key, t).run();
  if (!await account(env, user).startExport(user, id, history2, tz)) {
    await env.DB.prepare("UPDATE exports SET status = 'failed' WHERE id = ?").bind(id).run();
    fail("rate_limited", "an export is already being made", { retry_after: 60 });
  }
  return exportBody(row);
}
__name(startExport, "startExport");
async function exportsOf(env, user) {
  const rows = await env.DB.prepare("SELECT * FROM exports WHERE user_id = ? ORDER BY created_at DESC LIMIT 10").bind(user).all();
  return rows.results.map((r) => exportBody(r));
}
__name(exportsOf, "exportsOf");
async function exportStatus(env, user, id) {
  const r = await env.DB.prepare("SELECT * FROM exports WHERE id = ? AND user_id = ?").bind(id, user).first();
  if (!r) fail("not_found", "no such export");
  if (r.status !== "ready" || r.expires_at < now()) return exportBody(r);
  const token = newId("") + newId("");
  await env.DB.prepare("UPDATE exports SET token_hash = ? WHERE id = ? AND user_id = ?").bind(await sha256hex(token), id, user).run();
  return exportBody(r, `${env.PUBLIC_API.replace(/\/$/, "")}/v1/exports/${id}/${token}`);
}
__name(exportStatus, "exportStatus");
async function downloadExport(env, ctx, id, token, day2 = null, zone = null) {
  const r = await env.DB.prepare("SELECT * FROM exports WHERE id = ?").bind(id).first();
  const gone = /* @__PURE__ */ __name(() => fail("not_found", "this download link was used already or has expired; make a new export"), "gone");
  if (!r || r.status !== "ready" || !r.token_hash || r.expires_at < now() || r.token_hash !== await sha256hex(token)) return gone();
  const used = await env.DB.prepare("UPDATE exports SET token_hash = NULL WHERE id = ? AND token_hash = ? AND status = 'ready'").bind(id, r.token_hash).run();
  if (used.meta.changes !== 1) return gone();
  const o = await env.OBJECTS.get(r.r2_key);
  if (!o) return gone();
  const { readable, writable } = new FixedLengthStream(o.size);
  ctx.waitUntil(o.body.pipeTo(writable).catch(() => {
  }));
  return new Response(readable, { headers: {
    "Content-Type": "application/zip",
    "Content-Disposition": `attachment; filename="Quiet export ${exportDay(r.created_at, day2, zone)}.zip"`,
    "Cache-Control": "no-store",
    "X-Content-Type-Options": "nosniff"
  } });
}
__name(downloadExport, "downloadExport");
function exportDay(t, day2, zone) {
  if (day2 && /^\d{4}-\d\d-\d\d$/.test(day2)) return day2;
  if (zone) try {
    return new Intl.DateTimeFormat("en-CA", { timeZone: zone, year: "numeric", month: "2-digit", day: "2-digit" }).format(new Date(t));
  } catch {
  }
  return new Date(t).toISOString().slice(0, 10);
}
__name(exportDay, "exportDay");
function e2eeMode(env) {
  if (env.E2EE === "opt-in" || env.E2EE === "default" || env.E2EE === "off") return env.E2EE;
  return env.MODE === "selfhost" ? "opt-in" : "off";
}
__name(e2eeMode, "e2eeMode");
function status(env) {
  const e2ee2 = e2eeMode(env);
  return { ok: true, protocol: P.protocol, min_protocol: 1, min_app: env.MIN_APP ?? null, message: null, e2ee: e2ee2 };
}
__name(status, "status");
async function due(env) {
  const t = now();
  const libs = (await env.DB.prepare("SELECT l.id, l.user_id FROM libraries l JOIN users u ON u.id = l.user_id WHERE l.deleted_at IS NOT NULL AND l.deleted_at < ? AND u.deleted_at IS NULL LIMIT 200").bind(t - UNDELETE_DAYS * DAY4).all()).results;
  const byUser = /* @__PURE__ */ new Map();
  for (const l of libs) byUser.set(l.user_id, [...byUser.get(l.user_id) ?? [], l.id]);
  for (const [user, ids] of [...byUser].slice(0, 10)) await account(env, user).dropLibraries(user, ids);
  const gone = (await env.DB.prepare("SELECT id FROM users WHERE deleted_at IS NOT NULL AND deleted_at < ? LIMIT 5").bind(t - 6e5).all()).results;
  for (const u of gone) await account(env, u.id).startPurge(u.id);
  const old = (await env.DB.prepare("SELECT id, r2_key FROM exports WHERE status IN ('ready', 'downloaded') AND expires_at IS NOT NULL AND expires_at < ? LIMIT 500").bind(t).all()).results;
  if (old.length) await env.OBJECTS.delete(old.map((e) => e.r2_key));
  const stmts = [];
  for (let i = 0; i < old.length; i += 90) {
    const ids = old.slice(i, i + 90).map((e) => e.id);
    stmts.push(env.DB.prepare(`UPDATE exports SET status = CASE status WHEN 'ready' THEN 'expired' ELSE status END, expires_at = NULL, token_hash = NULL WHERE id IN (${ids.map(() => "?").join(",")})`).bind(...ids));
  }
  stmts.push(env.DB.prepare("UPDATE exports SET status = 'failed' WHERE status = 'running' AND created_at < ?").bind(t - 2 * DAY4));
  stmts.push(env.DB.prepare("DELETE FROM exports WHERE status != 'running' AND created_at < ? AND expires_at IS NULL").bind(t - 30 * DAY4));
  await env.DB.batch(stmts);
  const late = (await env.DB.prepare("SELECT id FROM users WHERE deleted_at IS NULL AND created_at < ? AND (gc_at IS NULL OR gc_at < ?) ORDER BY gc_at LIMIT 15").bind(t - 2 * DAY4, t - 2 * DAY4).all()).results;
  for (const u of late) await account(env, u.id).scheduleGc(u.id);
}
__name(due, "due");
async function wrap(f) {
  try {
    return { ok: true, value: await f() };
  } catch (e) {
    if (e instanceof ApiError) return { ok: false, code: e.code, message: e.message, ...e.extra.retry_after ? { retry_after: e.extra.retry_after } : {} };
    console.error(e);
    return { ok: false, code: "internal", message: "something went wrong on our side" };
  }
}
__name(wrap, "wrap");
function internalApi(env) {
  return {
    /** `ip`: the browser's address (the web Worker's request's CF-Connecting-IP), counted against `auth_per_ip_per_minute`. */
    signIn: /* @__PURE__ */ __name((idToken, nonce, deviceName, ip = null) => wrap(async () => {
      await limitSignIn(env, ip);
      return signInWith(env, { id_token: idToken, device_id: "", device_name: deviceName, platform: "web" }, "web", nonce ?? void 0, ip);
    }), "signIn"),
    /** Apple's form post, read by the web Worker: the token, its code and the nonce it sent (in the clear). */
    signInApple: /* @__PURE__ */ __name((identityToken, code, nonce, name, deviceName, ip = null) => wrap(async () => {
      await limitSignIn(env, ip);
      const b = { identity_token: identityToken, authorization_code: code ?? void 0, nonce, name, device_id: "", device_name: deviceName, platform: "web" };
      return signInAppleWith(env, b, "web", ip);
    }), "signInApple"),
    /** The web's sign-in page asking for a code (`ip`: the browser's). */
    emailStart: /* @__PURE__ */ __name((address, ip = null) => wrap(async () => {
      await limitSignIn(env, ip);
      return start(env, normalize(address), ip);
    }), "emailStart"),
    /** The code typed there, for a 'web' session. */
    signInEmail: /* @__PURE__ */ __name((address, code, deviceName, ip = null) => wrap(async () => {
      await limitSignIn(env, ip);
      return signInEmailWith(env, { email: address, code, device_id: "", device_name: deviceName, platform: "web" }, "web", ip);
    }), "signInEmail"),
    /** Another way to sign in, added on the web's account page (`nonce`: the one sent Google). */
    link: /* @__PURE__ */ __name((user, b, nonce) => wrap(() => link(env, user, b, nonce ?? void 0)), "link"),
    unlink: /* @__PURE__ */ __name((user, provider) => wrap(() => unlink(env, user, provider)), "unlink"),
    me: /* @__PURE__ */ __name((user) => wrap(() => me(env, user)), "me"),
    libraries: /* @__PURE__ */ __name((user) => wrap(async () => ({ libraries: await libraries(env, user), deleted: await deletedLibraries(env, user) })), "libraries"),
    deleteLibrary: /* @__PURE__ */ __name((user, id) => wrap(() => deleteLibrary(env, user, id)), "deleteLibrary"),
    undeleteLibrary: /* @__PURE__ */ __name((user, id) => wrap(() => undeleteLibrary(env, user, id)), "undeleteLibrary"),
    /** `current`: the web session's token hash, to mark it in the list. */
    sessions: /* @__PURE__ */ __name((user, current) => wrap(() => sessionsOf(env, user, current)), "sessions"),
    /** `id` null: every session of the account, the web one asking too. */
    revokeSessions: /* @__PURE__ */ __name((user, id, current) => wrap(() => revokeSessions(env, user, id, current)), "revokeSessions"),
    deleteAccount: /* @__PURE__ */ __name((user, confirm) => wrap(() => deleteAccount(env, user, confirm)), "deleteAccount"),
    startExport: /* @__PURE__ */ __name((user, history2, tz = null) => wrap(() => startExport(env, user, history2, tz)), "startExport"),
    exports: /* @__PURE__ */ __name((user) => wrap(() => exportsOf(env, user)), "exports"),
    exportStatus: /* @__PURE__ */ __name((user, id) => wrap(() => exportStatus(env, user, id)), "exportStatus"),
    status: /* @__PURE__ */ __name(() => wrap(async () => status(env)), "status")
  };
}
__name(internalApi, "internalApi");

// src/library.ts
import { DurableObject as DurableObject4 } from "cloudflare:workers";

// src/versions.ts
function create(sql) {
  sql.exec(`CREATE TABLE IF NOT EXISTS file_versions (
      path TEXT NOT NULL, seq INTEGER NOT NULL, commit_sha TEXT NOT NULL,
      sha TEXT,                        -- NULL: removed
      size INTEGER NOT NULL DEFAULT 0, time INTEGER NOT NULL, device_name TEXT NOT NULL DEFAULT '',
      PRIMARY KEY (path, seq)) WITHOUT ROWID`);
}
__name(create, "create");
function record(sql, seq, commit, time, deviceName, changes2) {
  for (const c of changes2) {
    const prev = sql.exec("SELECT sha FROM file_versions WHERE path = ? ORDER BY seq DESC LIMIT 1", c.path).toArray()[0];
    if (prev ? prev.sha === c.sha : c.sha === null) continue;
    sql.exec("INSERT OR IGNORE INTO file_versions (path, seq, commit_sha, sha, size, time, device_name) VALUES (?, ?, ?, ?, ?, ?, ?)", c.path, seq, commit, c.sha, c.size, time, deviceName);
  }
}
__name(record, "record");
function history(sql, path) {
  const rows = sql.exec("SELECT commit_sha, sha, size, time, device_name FROM file_versions WHERE path = ? ORDER BY seq DESC LIMIT 501", path).toArray().map((v) => ({ commit: v.commit_sha, sha: v.sha, size: v.size, time: v.time, device_name: v.device_name }));
  return rows.filter((v, i) => i + 1 >= rows.length ? i < 500 : rows[i + 1].sha !== v.sha);
}
__name(history, "history");
var LAST = "WITH last AS (SELECT path, sha, size, MAX(seq) AS seq FROM file_versions GROUP BY path)";
var OLD = `${LAST}, cur AS (SELECT sha FROM last WHERE sha IS NOT NULL),
  old AS (SELECT DISTINCT path, sha, size FROM file_versions WHERE sha IS NOT NULL AND sha NOT IN (SELECT sha FROM cur))`;
var KIND = `CASE WHEN path LIKE '.quiet/trash/%' THEN 'trash' WHEN path LIKE '.quiet/%' THEN 'other'
  WHEN path LIKE '.assets/%' OR path LIKE '%/.assets/%' OR ${["png", "jpg", "jpeg", "gif", "webp", "bmp", "pdf"].map((e) => `lower(path) LIKE '%.${e}'`).join(" OR ")} THEN 'attachments' ELSE 'documents' END`;
var LARGEST = 20;
var ext = /* @__PURE__ */ __name((es) => es.map((e) => `lower(path) LIKE '%.${e}'`).join(" OR "), "ext");
var IN_ASSETS = "(path LIKE '.assets/%' OR path LIKE '%/.assets/%')";
var TYPE = `CASE WHEN path LIKE '.quiet/trash/%' THEN 'trash' WHEN path LIKE '.quiet/%' THEN 'internal'
  WHEN lower(path) LIKE '%.sqlite' THEN 'tables'
  WHEN ${ext(["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "heic", "avif", "tif", "tiff"])} THEN 'pictures'
  WHEN NOT ${IN_ASSETS} AND (${ext(["xml", "md", "markdown", "mdown", "mdx", "excalidraw"])}) THEN 'documents' ELSE 'files' END`;
var SUPERSEDED = "(f.sha IS NULL OR EXISTS (SELECT 1 FROM file_versions g WHERE g.path = f.path AND g.seq > f.seq))";
var USER_PATH = "path NOT LIKE '.quiet/%'";
var INTERNAL = "(path LIKE '.quiet/%' AND path NOT LIKE '.quiet/trash/%')";
var all = /* @__PURE__ */ __name((sql, q, ...args) => sql.exec(q, ...args).toArray(), "all");
var one = /* @__PURE__ */ __name((sql, q, ...args) => sql.exec(q, ...args).toArray()[0] ?? {}, "one");
function age(sql, b, r) {
  if (b <= 0) return 0;
  return one(sql, `WITH gone AS (SELECT f.sha, f.size FROM file_versions f WHERE f.seq <= ?1 AND f.sha IS NOT NULL
      AND EXISTS (SELECT 1 FROM file_versions g WHERE g.path = f.path AND g.seq > f.seq AND g.seq <= ?2)),
    stay AS (SELECT f.sha FROM file_versions f WHERE f.sha IS NOT NULL AND (f.seq > ?1
      OR NOT EXISTS (SELECT 1 FROM file_versions g WHERE g.path = f.path AND g.seq > f.seq AND g.seq <= ?2)))
    SELECT COALESCE(SUM(size), 0) AS bytes FROM (SELECT sha, MAX(size) AS size FROM gone WHERE sha NOT IN (SELECT sha FROM stay) GROUP BY sha)`, b, r).bytes ?? 0;
}
__name(age, "age");
function space2(sql, cuts) {
  const zero = /* @__PURE__ */ __name(() => ({ bytes: 0, files: 0 }), "zero");
  const k = { documents: zero(), attachments: zero(), trash: zero(), other: zero() };
  for (const r of all(sql, `${LAST} SELECT ${KIND} AS kind, COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes FROM last WHERE sha IS NOT NULL GROUP BY kind`)) k[r.kind] = { bytes: r.bytes, files: r.files };
  const ty = { documents: zero(), pictures: zero(), files: zero(), tables: zero(), internal: zero(), trash: zero() };
  for (const r of all(sql, `${LAST} SELECT ${TYPE} AS type, COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes FROM last WHERE sha IS NOT NULL GROUP BY type`)) ty[r.type] = { bytes: r.bytes, files: r.files };
  const largest = all(sql, `${LAST} SELECT path, size FROM last WHERE sha IS NOT NULL ORDER BY size DESC LIMIT ${LARGEST}`);
  const hist = all(sql, `${OLD} SELECT old.path AS path, COUNT(*) AS versions, SUM(old.size) AS bytes, COALESCE((SELECT last.sha IS NULL FROM last WHERE last.path = old.path), 1) AS deleted
      FROM old GROUP BY old.path ORDER BY bytes DESC LIMIT ${LARGEST}`);
  const h = one(sql, `${OLD} SELECT COALESCE(SUM(size), 0) AS bytes, (SELECT COUNT(DISTINCT path) FROM old) AS files FROM (SELECT sha, MAX(size) AS size FROM old GROUP BY sha)`);
  const g = one(sql, `${OLD} SELECT COALESCE(SUM(size), 0) AS bytes, (SELECT COUNT(DISTINCT path) FROM old WHERE path IN (SELECT path FROM last WHERE sha IS NULL)) AS files
      FROM (SELECT sha, MAX(size) AS size FROM old WHERE path IN (SELECT path FROM last WHERE sha IS NULL) GROUP BY sha)`);
  const hi = one(sql, `${OLD} SELECT COALESCE(SUM(size), 0) AS bytes, (SELECT COUNT(DISTINCT path) FROM old WHERE ${INTERNAL}) AS files FROM (SELECT sha, MAX(size) AS size FROM old WHERE ${INTERNAL} GROUP BY sha)`);
  const d = one(sql, `${LAST} SELECT COUNT(*) AS groups, COALESCE(SUM(n), 0) AS files, COALESCE(SUM(size * (n - 1)), 0) AS bytes
      FROM (SELECT sha, COUNT(*) AS n, MAX(size) AS size FROM last WHERE sha IS NOT NULL AND ${USER_PATH} AND size > 0 GROUP BY sha HAVING COUNT(*) > 1)`);
  const freed = /* @__PURE__ */ __name((i) => cuts[i] ? age(sql, cuts[i].b, cuts[i].r) : 0, "freed");
  const current = Object.values(k).reduce((a, b) => ({ bytes: a.bytes + b.bytes, files: a.files + b.files }), zero());
  return {
    current,
    kinds: k,
    history: { bytes: h.bytes ?? 0, files: h.files ?? 0 },
    largest: largest.map((r) => ({ path: r.path, size: r.size })),
    largest_history: hist.map((r) => ({ path: r.path, bytes: r.bytes, versions: r.versions, deleted: !!r.deleted })),
    types: ty,
    history_deleted: { bytes: g.bytes ?? 0, files: g.files ?? 0 },
    history_internal: { bytes: hi.bytes ?? 0, files: hi.files ?? 0 },
    history_age: { d7: freed(0), d30: freed(1), d90: freed(2) },
    duplicates: { groups: d.groups ?? 0, files: d.files ?? 0, bytes: d.bytes ?? 0 }
  };
}
__name(space2, "space");
function none() {
  const zero = /* @__PURE__ */ __name(() => ({ bytes: 0, files: 0 }), "zero");
  return {
    current: zero(),
    kinds: { documents: zero(), attachments: zero(), trash: zero(), other: zero() },
    history: zero(),
    largest: [],
    largest_history: [],
    types: { documents: zero(), pictures: zero(), files: zero(), tables: zero(), internal: zero(), trash: zero() },
    history_deleted: zero(),
    history_internal: zero(),
    history_age: { d7: 0, d30: 0, d90: 0 },
    duplicates: { groups: 0, files: 0, bytes: 0 }
  };
}
__name(none, "none");
var VIEWS = ["files", "history", "duplicates"];
var TYPES = ["all", "documents", "pictures", "files", "tables"];
var SORTS = ["size", "name", "time", "versions"];
function files(sql, q) {
  const pick = /* @__PURE__ */ __name((v, all2) => all2.includes(v) ? v : all2[0], "pick");
  const view = pick(q.view, VIEWS), type = pick(q.type, TYPES), sort = pick(q.sort, SORTS);
  const offset = Math.max(0, Math.floor(Number(q.offset) || 0)), limit = Math.min(200, Math.max(1, Math.floor(Number(q.limit) || 50)));
  const typed = type === "all" ? "" : `AND (${TYPE}) = '${type}'`;
  const base = `${LAST}, cur AS (SELECT sha FROM last WHERE sha IS NOT NULL),
    olds AS (SELECT path, COUNT(DISTINCT sha) AS versions, SUM(size) AS bytes FROM (SELECT DISTINCT path, sha, size FROM file_versions WHERE sha IS NOT NULL AND sha NOT IN (SELECT sha FROM cur)) GROUP BY path),
    lastgood AS (SELECT f.path, f.size, f.sha FROM file_versions f JOIN (SELECT path, MAX(seq) AS seq FROM file_versions WHERE sha IS NOT NULL GROUP BY path) m ON m.path = f.path AND m.seq = f.seq),
    copies AS (SELECT sha, COUNT(*) AS n FROM last WHERE sha IS NOT NULL AND ${USER_PATH} GROUP BY sha),
    rows AS (SELECT last.path AS path, CASE WHEN last.sha IS NULL THEN COALESCE(lastgood.size, 0) ELSE last.size END AS size, COALESCE(last.sha, lastgood.sha) AS sha,
      (SELECT time FROM file_versions WHERE path = last.path AND seq = last.seq) AS time,
      COALESCE(olds.versions, 0) AS versions, COALESCE(olds.bytes, 0) AS history_bytes, last.sha IS NULL AS deleted, COALESCE(copies.n, 0) AS copies
      FROM last LEFT JOIN olds ON olds.path = last.path LEFT JOIN lastgood ON lastgood.path = last.path LEFT JOIN copies ON copies.sha = last.sha WHERE ${USER_PATH.replace("path", "last.path")})`;
  const where = view === "files" ? "NOT deleted" : view === "history" ? "history_bytes > 0" : "NOT deleted AND copies > 1 AND size > 0";
  const order = view === "duplicates" ? "size * copies DESC, sha, path" : { size: view === "history" ? "history_bytes DESC, path" : "size DESC, path", name: "path COLLATE NOCASE", time: "time DESC, path", versions: "versions DESC, history_bytes DESC, path" }[sort];
  const total = one(sql, `${base} SELECT COUNT(*) AS n FROM rows WHERE (${where}) ${typed}`).n ?? 0;
  const items = all(sql, `${base} SELECT * FROM rows WHERE (${where}) ${typed} ORDER BY ${order} LIMIT ? OFFSET ?`, limit, offset);
  return {
    total,
    items: items.map((r) => ({ path: r.path, size: r.size ?? 0, sha: r.sha ?? null, time: r.time ?? 0, versions: r.versions ?? 0, history_bytes: r.history_bytes ?? 0, deleted: !!r.deleted, copies: r.copies ?? 0, group: view === "duplicates" ? r.sha : null }))
  };
}
__name(files, "files");
function clearFiles(sql, b) {
  const conds = [];
  for (let i = 0; i < b.paths.length; i += 90) {
    const part = b.paths.slice(i, i + 90);
    conds.push({ sql: `f.path IN (${part.map(() => "?").join(",")})`, args: part });
  }
  if (b.deleted) conds.push({ sql: "f.path IN (SELECT path FROM (SELECT path, sha, MAX(seq) FROM file_versions GROUP BY path) WHERE sha IS NULL)", args: [] });
  if (b.internal) conds.push({ sql: INTERNAL.replaceAll("path", "f.path"), args: [] });
  const forget = [];
  for (const c of conds) forget.push(...all(sql, `SELECT DISTINCT f.path, f.sha FROM file_versions f WHERE f.sha IS NOT NULL AND ${SUPERSEDED} AND ${c.sql}`, ...c.args));
  for (const c of conds) sql.exec(`DELETE FROM file_versions AS f WHERE ${SUPERSEDED} AND ${c.sql}`, ...c.args);
  return forget;
}
__name(clearFiles, "clearFiles");
function cleared(sql, last, kept) {
  sql.exec("DELETE FROM file_versions AS f WHERE f.seq <= ?1 AND (f.sha IS NULL OR EXISTS (SELECT 1 FROM file_versions g WHERE g.path = f.path AND g.seq > f.seq AND g.seq <= ?2))", last, kept);
  sql.exec("DELETE FROM file_versions AS f WHERE f.sha IS NULL AND NOT EXISTS (SELECT 1 FROM file_versions g WHERE g.path = f.path AND g.seq < f.seq AND g.sha IS NOT NULL)");
}
__name(cleared, "cleared");
function dropSeqs(sql, seqs) {
  if (seqs.length) sql.exec("DELETE FROM file_versions WHERE seq IN (SELECT value FROM json_each(?))", JSON.stringify(seqs));
}
__name(dropSeqs, "dropSeqs");
function expire(sql, paths) {
  for (const p of paths) sql.exec("DELETE FROM file_versions WHERE path = ? AND seq <= ?", p.path, p.seq);
}
__name(expire, "expire");

// src/library.ts
var LIVE_INLINE_BYTES = 256 * 1024;
var LIVE_MAX_BYTES = 1e3 * 1024;
var HOUR2 = 36e5;
var DAY5 = 24 * HOUR2;
function thin(rows, now2) {
  const keep2 = [], drop2 = [];
  const seen = /* @__PURE__ */ new Set();
  rows.forEach((r, i) => {
    let bucket = null;
    if (i > 0 && r.at < now2 - 30 * DAY5) bucket = r.at < now2 - 365 * DAY5 ? `d${Math.floor(r.at / DAY5)}` : `h${Math.floor(r.at / HOUR2)}`;
    if (bucket === null || !seen.has(bucket)) {
      if (bucket) seen.add(bucket);
      keep2.push(r.seq);
    } else drop2.push(r.seq);
  });
  return { keep: keep2, drop: drop2 };
}
__name(thin, "thin");
var Library = class extends DurableObject4 {
  static {
    __name(this, "Library");
  }
  sql;
  gone = false;
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS log (
        seq INTEGER PRIMARY KEY, commit_sha TEXT NOT NULL, parent TEXT, time INTEGER NOT NULL,
        device_name TEXT NOT NULL, message TEXT NOT NULL, device TEXT NOT NULL DEFAULT '', at INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v);`);
    const cols = new Set(this.sql.exec("PRAGMA table_info(log)").toArray().map((r) => r.name));
    if (!cols.has("bytes")) this.sql.exec("ALTER TABLE log ADD COLUMN bytes INTEGER NOT NULL DEFAULT 0; ALTER TABLE log ADD COLUMN files INTEGER NOT NULL DEFAULT 0;");
    this.sql.exec("CREATE INDEX IF NOT EXISTS log_commit ON log(commit_sha)");
    create(this.sql);
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair(JSON.stringify({ type: "ping" }), JSON.stringify({ type: "pong" })));
  }
  /**
   * The history index came here from D1 (versions.ts): once per library, its rows there are copied in before anything
   * reads or writes it, with no other call in between. `lib` is this library's id, which a Durable Object doesn't know.
   */
  async ready(lib) {
    if (this.indexed || this.gone) return;
    if (this.get("versions") === 1) {
      this.indexed = true;
      return;
    }
    await this.ctx.blockConcurrencyWhile(async () => {
      if (this.get("versions") === 1) return;
      let after = ["", -1];
      for (; ; ) {
        const rows = (await this.env.DB.prepare("SELECT path, seq, commit_sha, sha, size, time, device_name FROM file_versions WHERE library_id = ? AND (path, seq) > (?, ?) ORDER BY path, seq LIMIT 5000").bind(lib, after[0], after[1]).all()).results;
        for (const r of rows) this.sql.exec("INSERT OR IGNORE INTO file_versions (path, seq, commit_sha, sha, size, time, device_name) VALUES (?, ?, ?, ?, ?, ?, ?)", r.path, r.seq, r.commit_sha, r.sha, r.size, r.time, r.device_name);
        if (rows.length < 5e3) break;
        after = [rows[rows.length - 1].path, rows[rows.length - 1].seq];
      }
      this.set("versions", 1);
    });
    this.indexed = true;
  }
  indexed = false;
  get(k) {
    return this.sql.exec("SELECT v FROM meta WHERE k = ?", k).toArray()[0]?.v ?? null;
  }
  set(k, v) {
    this.sql.exec("INSERT OR REPLACE INTO meta (k, v) VALUES (?, ?)", k, v);
  }
  head() {
    if (this.gone) return { commit: null, seq: 0 };
    const r = this.sql.exec("SELECT seq, commit_sha FROM log ORDER BY seq DESC LIMIT 1").toArray()[0];
    return r ? { commit: r.commit_sha, seq: r.seq } : { commit: null, seq: 0 };
  }
  /** The library's owner, set by its first head move; another account's calls are refused. */
  owns(user) {
    const owner2 = this.get("user");
    return owner2 === null || owner2 === user;
  }
  /** Moves the head from `expect` to `commit` once the account confirms the commit is whole. */
  async move(lib, user, expect, commit, device, enc3 = "none") {
    if (this.gone) return { ok: false, code: "not_found", message: "no such library" };
    await this.ready(lib);
    if (!this.owns(user)) return { ok: false, code: "bad_object", message: "not this account's library" };
    if (this.get("user") === null) this.set("user", user);
    const head = this.head();
    if (head.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head };
    const since = Date.now() - P.commit_window_seconds * 1e3;
    const recent = this.sql.exec("SELECT COUNT(*) AS n, MIN(at) AS first FROM log WHERE at > ?", since).one();
    if (recent.n >= P.commits_per_window) {
      const wait = Math.max(1, Math.ceil((recent.first - since) / 1e3));
      return { ok: false, code: "rate_limited", message: "too many changes at once", retry_after: wait };
    }
    const account2 = this.env.ACCOUNT.get(this.env.ACCOUNT.idFromName(user));
    const v = await account2.verify(commit, expect, user);
    if (!v.ok) return { ok: false, code: v.code, message: v.message, missing: v.missing };
    const x1 = enc3 === "x1" || this.get("enc") === "x1";
    if (!!v.sealed !== x1) return { ok: false, code: "bad_object", message: x1 ? "this library is end-to-end encrypted" : "this library isn't end-to-end encrypted" };
    const now2 = this.head();
    if (now2.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head: now2 };
    const prev = this.sql.exec("SELECT bytes, files FROM log WHERE seq = ?", now2.seq).toArray()[0];
    const bytes = Math.max(0, (prev?.bytes ?? 0) + v.bytes), files2 = Math.max(0, (prev?.files ?? 0) + v.files);
    const seq = now2.seq + 1;
    this.sql.exec(
      "INSERT INTO log (seq, commit_sha, parent, time, device_name, message, device, at, bytes, files) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      seq,
      commit,
      v.parent,
      v.time,
      v.device_name,
      v.message,
      device,
      Date.now(),
      bytes,
      files2
    );
    record(this.sql, seq, commit, v.time, v.device_name, v.changes);
    const moved2 = { commit, seq };
    const msg = JSON.stringify({ type: "head", ...moved2 }), fed = [];
    for (const ws of this.ctx.getWebSockets()) {
      const tags = this.ctx.getTags(ws);
      if (tags.includes(`device:${device}`)) continue;
      if (tags.includes(`caps:${CAPS_CHANGES}`)) {
        fed.push(ws);
        continue;
      }
      try {
        ws.send(msg);
      } catch {
      }
    }
    if (fed.length) this.ctx.waitUntil(this.feed(fed, account2, user, moved2, v.parent, msg));
    return { ok: true, head: moved2, entry: { seq, commit, parent: v.parent, time: v.time, device_name: v.device_name, message: v.message }, changes: v.changes, bytes, files: files2 };
  }
  /**
   * A plaintext library swapped for its encrypted copy (cloud-e2ee.md §8): `commits` (oldest first,
   * the new head last) each complete over the one before, the head still `expect`. The encrypted
   * chain is appended to the log, then the plaintext entries and their history index are dropped.
   * Returns the head and the plaintext commits let go of; the caller marks the library and has the
   * account collect what nothing reaches any more.
   */
  async encrypt(lib, user, expect, commits, device, times = []) {
    if (this.gone) return { ok: false, code: "not_found", message: "no such library" };
    await this.ready(lib);
    if (!this.owns(user)) return { ok: false, code: "bad_object", message: "not this account's library" };
    if (this.get("enc") === "x1") return { ok: true, head: this.head(), dropped: 0 };
    if (this.get("user") === null) this.set("user", user);
    const head = this.head();
    if (head.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head };
    const account2 = this.env.ACCOUNT.get(this.env.ACCOUNT.idFromName(user));
    const v = await account2.verifySealedChain(commits, null, user);
    if (!v.ok) return { ok: false, code: v.code, message: v.message, missing: v.missing };
    const checked = commits.map((commit, i) => ({ commit, time: v.times[i], parent: i ? commits[i - 1] : null }));
    const prev = commits.length ? commits[commits.length - 1] : null;
    const now2 = this.head();
    if (now2.commit !== expect) return { ok: false, code: "head_moved", message: "another device synced first", head: now2 };
    const old = this.sql.exec("SELECT seq FROM log").toArray().map((r) => r.seq);
    let seq = now2.seq;
    const t = Date.now();
    const at = /* @__PURE__ */ __name((i) => {
      const x = times[i];
      return Number.isFinite(x) && x > 0 && x <= t ? x : t;
    }, "at");
    checked.forEach((c, i) => this.sql.exec("INSERT INTO log (seq, commit_sha, parent, time, device_name, message, device, at, bytes, files) VALUES (?, ?, ?, ?, '', '', ?, ?, 0, 0)", ++seq, c.commit, c.parent, c.time, device, at(i)));
    for (let i = 0; i < old.length; i += 90) {
      const part = old.slice(i, i + 90);
      this.sql.exec(`DELETE FROM log WHERE seq IN (${part.map(() => "?").join(",")})`, ...part);
    }
    this.sql.exec("DELETE FROM file_versions");
    this.set("enc", "x1");
    const moved2 = { commit: prev, seq };
    const msg = JSON.stringify({ type: "head", ...moved2 });
    for (const ws of this.ctx.getWebSockets()) try {
      ws.send(msg);
    } catch {
    }
    return { ok: true, head: moved2, dropped: old.length };
  }
  /** Sends `moved` to devices that take it with its changes ([`Fed`]); the plain head when that can't be. */
  async feed(to, account2, user, moved2, from, plain) {
    let out = plain;
    try {
      const b = await pull(this.env, user, account2, moved2, from, moved2.commit, LIVE_INLINE_BYTES, { from });
      if (b.length <= LIVE_MAX_BYTES) out = b;
    } catch {
    }
    for (const ws of to) try {
      ws.send(out);
    } catch {
    }
  }
  /**
   * Restores the whole library to `commit` (§5.2): a new commit on top of the
   * head whose tree is that commit's, so history is never rewritten. Only a
   * commit in this library's log can be restored.
   */
  async restore(lib, user, commit, device, deviceName) {
    if (this.gone || this.get("user") === null || !this.owns(user)) return { ok: false, code: "not_found", message: "no such library" };
    if (!this.sql.exec("SELECT 1 FROM log WHERE commit_sha = ? LIMIT 1", commit).toArray().length)
      return { ok: false, code: "not_found", message: "that version isn't in this library's history" };
    const head = this.head();
    const account2 = this.env.ACCOUNT.get(this.env.ACCOUNT.idFromName(user));
    const made2 = await account2.restoreCommit(commit, head.commit, device, deviceName);
    if (!made2.ok) return { ok: false, code: made2.code, message: made2.message };
    if (made2.sha === null) return { ok: true, head, unchanged: true };
    return this.move(lib, user, head.commit, made2.sha, device);
  }
  log(before, limit) {
    if (this.gone) return [];
    return this.sql.exec("SELECT seq, commit_sha, parent, time, device_name, message FROM log WHERE seq < ? ORDER BY seq DESC LIMIT ?", before, limit).toArray().map((r) => ({ seq: r.seq, commit: r.commit_sha, parent: r.parent, time: r.time, device_name: r.device_name, message: r.message }));
  }
  /** Every commit in the log, oldest first, with its time: for an export with history. */
  commits(user) {
    if (this.gone || !this.owns(user)) return [];
    return this.sql.exec("SELECT commit_sha, time FROM log ORDER BY seq").toArray().map((r) => ({ commit: r.commit_sha, time: r.time }));
  }
  /** Applies the retention rule and lists what is left, for garbage collection. */
  async thin(lib, user, now2, since = now2) {
    if (this.gone || !this.owns(user)) return { head: null, retained: [], recent: [], seq: 0, removed: [] };
    await this.ready(lib);
    const rows = this.sql.exec("SELECT seq, at FROM log ORDER BY seq DESC").toArray();
    const { drop: drop2 } = thin(rows, now2);
    for (let i = 0; i < drop2.length; i += 90) {
      const part = drop2.slice(i, i + 90);
      this.sql.exec(`DELETE FROM log WHERE seq IN (${part.map(() => "?").join(",")})`, ...part);
    }
    dropSeqs(this.sql, drop2);
    const left = this.sql.exec("SELECT seq, commit_sha, at FROM log ORDER BY seq DESC").toArray();
    const retained = left.map((r) => r.commit_sha);
    const before = left.findIndex((r) => r.at < since);
    const recent = before < 0 ? retained : retained.slice(0, before + 1);
    return { head: retained[0] ?? null, retained, recent, seq: left[0]?.seq ?? 0, removed: drop2 };
  }
  /**
   * 清除历史版本: every commit but the head leaves the log (`before`: only those that came before then, on the
   * server's clock), so only the files those left have are kept (the next collection removes the rest). The
   * seqs removed, and the first seq kept after them, for the history index.
   */
  async clearHistory(lib, user, before) {
    if (this.gone || !this.owns(user)) return { head: null, removed: [], kept: 0 };
    await this.ready(lib);
    const top = this.sql.exec("SELECT seq, commit_sha FROM log ORDER BY seq DESC LIMIT 1").toArray()[0];
    if (!top) return { head: null, removed: [], kept: 0 };
    const cut = before ?? Number.MAX_SAFE_INTEGER;
    const removed = this.sql.exec("SELECT seq FROM log WHERE seq < ? AND at < ?", top.seq, cut).toArray().map((r) => r.seq);
    this.sql.exec("DELETE FROM log WHERE seq < ? AND at < ?", top.seq, cut);
    const last = removed.length ? Math.max(...removed) : 0;
    const kept = this.sql.exec("SELECT MIN(seq) AS s FROM log WHERE seq > ?", last).one().s ?? top.seq;
    if (removed.length) cleared(this.sql, last, kept);
    return { head: top.commit_sha, removed, kept };
  }
  /** For each time, where clearing the history before it would cut: the last seq it removes (0: none) and the first it keeps. */
  cuts(times) {
    if (this.gone) return times.map(() => ({ b: 0, r: 0 }));
    const top = this.sql.exec("SELECT MAX(seq) AS s FROM log").one().s ?? 0;
    return times.map((t) => {
      const b = this.sql.exec("SELECT MAX(seq) AS s FROM log WHERE seq < ? AND at < ?", top, t).one().s ?? 0;
      const r = this.sql.exec("SELECT MIN(seq) AS s FROM log WHERE seq > ?", b).one().s ?? top;
      return { b, r };
    });
  }
  /** A file's versions, newest first (`POST …/history`). */
  async history(lib, user, path) {
    if (this.gone || !this.owns(user)) return [];
    await this.ready(lib);
    return history(this.sql, path);
  }
  /** 云端空间's figures for this folder; for one deleted (`deleted`), no figures for clearing by age. */
  async space(lib, user, deleted) {
    if (this.gone) return none();
    await this.ready(lib);
    if (!this.owns(user)) return none();
    const t = Date.now();
    return space2(this.sql, deleted ? [] : this.cuts([t - 7 * DAY5, t - 30 * DAY5, t - 90 * DAY5]));
  }
  /** 云端空间's list of this folder's files, history or duplicates. */
  async files(lib, user, q) {
    if (this.gone) return { total: 0, items: [] };
    await this.ready(lib);
    if (!this.owns(user)) return { total: 0, items: [] };
    return files(this.sql, q);
  }
  /** 清除历史版本 by file: what the collection is to pass over (versions.clearFiles). */
  async clearFiles(lib, user, b) {
    if (this.gone || !this.owns(user)) return [];
    await this.ready(lib);
    return clearFiles(this.sql, b);
  }
  /** Files whose space a collection let go of (versions.expire). */
  async expire(lib, user, paths) {
    if (this.gone || !this.owns(user)) return;
    await this.ready(lib);
    expire(this.sql, paths);
  }
  /** Removes everything: the library was deleted for good, or its account was. */
  async purge(user) {
    if (!this.gone && !this.owns(user)) return false;
    for (const ws of this.ctx.getWebSockets()) {
      try {
        ws.close(4410, "deleted");
      } catch {
      }
    }
    await this.ctx.storage.deleteAlarm();
    await this.ctx.storage.deleteAll();
    this.gone = true;
    return true;
  }
  /** Those sessions were ended (ops.revokeSessions): their feeds close, and coming back takes a sign-in. */
  signedOut(sessions) {
    const tags = new Set(sessions.map((s) => `session:${s}`));
    for (const ws of this.ctx.getWebSockets()) {
      if (this.ctx.getTags(ws).some((t) => tags.has(t))) try {
        ws.close(4401, "signed out");
      } catch {
      }
    }
  }
  /** The live feed: a WebSocket tagged with the device and the session, so its own moves aren't echoed back. */
  async fetch(req) {
    if (req.headers.get("Upgrade") !== "websocket") return new Response("expected a WebSocket", { status: 426 });
    const q = new URL(req.url).searchParams;
    const [client, server] = Object.values(new WebSocketPair());
    const caps = (q.get("caps") ?? "").split(",").filter((c) => c === CAPS_CHANGES || c === CAPS_PEERS).map((c) => `caps:${c}`);
    this.ctx.acceptWebSocket(server, [`device:${q.get("device") ?? ""}`, `session:${q.get("session") ?? ""}`, ...caps]);
    server.send(JSON.stringify({ type: "head", ...this.head() }));
    this.peers();
    const sub = (req.headers.get("Sec-WebSocket-Protocol") ?? "").split(",").map((x) => x.trim()).includes("quiet");
    return new Response(null, { status: 101, webSocket: client, ...sub ? { headers: { "Sec-WebSocket-Protocol": "quiet" } } : {} });
  }
  async webSocketMessage(ws, m) {
    if (m === JSON.stringify({ type: "ping" })) ws.send(JSON.stringify({ type: "pong" }));
  }
  async webSocketClose(ws, code) {
    try {
      ws.close(code, "bye");
    } catch {
    }
    this.peers(ws);
  }
  /** Tells each feed that asked (`caps:peers`) how many other devices have one open (`gone`: closing, not counted). */
  peers(gone) {
    const open2 = this.ctx.getWebSockets().filter((ws) => ws !== gone && ws.readyState !== WebSocket.CLOSING && ws.readyState !== WebSocket.CLOSED);
    const device = /* @__PURE__ */ __name((ws) => this.ctx.getTags(ws).find((t) => t.startsWith("device:")) ?? "", "device");
    const all2 = new Set(open2.map(device));
    for (const ws of open2) {
      if (!this.ctx.getTags(ws).includes(`caps:${CAPS_PEERS}`)) continue;
      const devices = all2.size - (all2.has(device(ws)) ? 1 : 0);
      try {
        ws.send(JSON.stringify({ type: "peers", devices }));
      } catch {
      }
    }
  }
};

// src/index.ts
var Internal = class extends WorkerEntrypoint {
  static {
    __name(this, "Internal");
  }
  api = internalApi(this.env);
  signIn(idToken, nonce, deviceName, ip = null) {
    return this.api.signIn(idToken, nonce, deviceName, ip);
  }
  signInApple(identityToken, code, nonce, name, deviceName, ip = null) {
    return this.api.signInApple(identityToken, code, nonce, name, deviceName, ip);
  }
  emailStart(email, ip = null) {
    return this.api.emailStart(email, ip);
  }
  signInEmail(email, code, deviceName, ip = null) {
    return this.api.signInEmail(email, code, deviceName, ip);
  }
  link(user, b, nonce) {
    return this.api.link(user, b, nonce);
  }
  unlink(user, provider) {
    return this.api.unlink(user, provider);
  }
  me(user) {
    return this.api.me(user);
  }
  libraries(user) {
    return this.api.libraries(user);
  }
  deleteLibrary(user, id) {
    return this.api.deleteLibrary(user, id);
  }
  undeleteLibrary(user, id) {
    return this.api.undeleteLibrary(user, id);
  }
  sessions(user, current) {
    return this.api.sessions(user, current);
  }
  revokeSessions(user, id, current) {
    return this.api.revokeSessions(user, id, current);
  }
  deleteAccount(user, confirm) {
    return this.api.deleteAccount(user, confirm);
  }
  startExport(user, history2, tz = null) {
    return this.api.startExport(user, history2, tz);
  }
  exports(user) {
    return this.api.exports(user);
  }
  exportStatus(user, id) {
    return this.api.exportStatus(user, id);
  }
  status() {
    return this.api.status();
  }
};
var index_default = {
  async fetch(req, env, ctx) {
    withObjects(env);
    const own = selfhost(env);
    if (own && req.method === "OPTIONS") return preflight(env, req);
    let r;
    try {
      if (own) {
        const status2 = req.method === "GET" && new URL(req.url).pathname === "/v1/status";
        const m = migrate(env);
        lazyDue(env, ctx, (e) => m.then(() => due(e)));
        if (status2) ctx.waitUntil(m.catch(() => {
        }));
        else await m;
      }
      r = own ? await selfRoute(req, env, ctx) : await route(req, env, ctx);
    } catch (e) {
      if (e instanceof ApiError) r = errorResponse(e);
      else {
        console.error(e);
        r = errorResponse(new ApiError("internal", own ? `the server failed: ${e instanceof Error ? e.message : String(e)}` : "something went wrong on our side"));
      }
    }
    return own ? withCors(env, req, hardened(r)) : hardened(r);
  },
  async scheduled(_c, env, ctx) {
    withObjects(env);
    if (selfhost(env)) await migrate(env);
    ctx.waitUntil(due(env));
  }
};
function hardened(r) {
  if (r.status === 101 || r.webSocket) return r;
  if (r.headers.get("Content-Type")?.startsWith("text/html")) return r;
  const h = new Headers(r.headers);
  h.set("X-Content-Type-Options", "nosniff");
  h.set("Content-Security-Policy", "default-src 'none'; sandbox; frame-ancestors 'none'");
  return new Response(r.body, { status: r.status, statusText: r.statusText, headers: h });
}
__name(hardened, "hardened");
async function selfRoute(req, env, ctx) {
  const url = new URL(req.url), base = url.origin, m = req.method, path = url.pathname.replace(/\/+$/, "") || "/";
  env.PUBLIC_API ||= base;
  if (m === "GET" && path === "/") return home(env, base, req);
  if (m === "GET" && path === "/pair") return pairPage(req);
  if (m === "POST" && path === "/setup") return claim(env, base, req);
  if (m === "POST" && path === "/link") return linkFor(env, base, req);
  if (m === "GET" && path === "/v1/status") return json({ ...status(env), mode: "selfhost", server: await info(env) });
  if (path === "/v1/auth/google" || path === "/v1/auth/apple" || path.startsWith("/v1/auth/email/") || path.startsWith("/v1/me/sign-ins")) fail("not_found", "this server has no accounts: connect with its key (POST /v1/auth/pair)");
  if (m === "DELETE" && path === "/v1/me") fail("forbidden", "a server of your own has no account to delete; remove the Worker in Cloudflare instead");
  const protocol = Number(req.headers.get(P.headers.protocol) ?? (req.headers.get("Upgrade")?.toLowerCase() === "websocket" ? url.searchParams.get("protocol") : null));
  if (m === "POST" && path === "/v1/auth/pair") {
    if (!(protocol >= 1)) fail("upgrade_required", "update Quiet to keep syncing");
    return json(await pair(env, req));
  }
  if (m === "POST" && (path === "/v1/pair" || path === "/v1/selfhost/key")) {
    if (!(protocol >= 1)) fail("upgrade_required", "update Quiet to keep syncing");
    const who = await authenticate(env, req, ctx);
    return json(path === "/v1/pair" ? await pairCode(env, base, who.session) : await rotate(env, base));
  }
  return route(req, env, ctx);
}
__name(selfRoute, "selfRoute");
async function route(req, env, ctx) {
  const url = new URL(req.url);
  const parts = url.pathname.split("/").filter(Boolean);
  const m = req.method;
  const is = /* @__PURE__ */ __name((method, ...path) => m === method && parts.length === path.length && path.every((p, i) => p === "*" || p === parts[i]), "is");
  if (is("GET", "v1", "status")) return json(status(env));
  if (is("GET", "v1", "exports", "*", "*")) return downloadExport(env, ctx, parts[2], parts[3], url.searchParams.get("day"), req.cf?.timezone ?? null);
  const ws = req.headers.get("Upgrade")?.toLowerCase() === "websocket";
  const protocol = Number(req.headers.get(P.headers.protocol) ?? (ws ? url.searchParams.get("protocol") : null));
  if (!(protocol >= 1)) fail("upgrade_required", "update Quiet to keep syncing");
  const seals = protocol >= 3 || appAtLeast(req.headers.get(P.headers.app), [0, 2, 7]);
  if (is("POST", "v1", "auth", "google")) return json(await signIn(env, req));
  if (is("POST", "v1", "auth", "apple")) return json(await signInApple(env, req));
  if (is("POST", "v1", "auth", "email", "start")) return json(await emailStart(env, req));
  if (is("POST", "v1", "auth", "email", "verify")) return json(await signInEmail(env, req));
  const who = await authenticate(env, req, ctx);
  const account2 = env.ACCOUNT.get(env.ACCOUNT.idFromName(who.user));
  if (!await account2.take("requests", 1, P.requests_per_minute, 6e4)) fail("rate_limited", "too many requests", { retry_after: 10 });
  if (is("POST", "v1", "auth", "logout")) {
    await revokeSessions(env, who.user, sessionId(who.session));
    return json({});
  }
  if (is("GET", "v1", "sessions")) return json({ sessions: await sessionsOf(env, who.user, who.session) });
  if (is("DELETE", "v1", "sessions") && url.searchParams.has("device")) return json(await revokeDevice(env, who.user, url.searchParams.get("device"), who.session));
  if (is("DELETE", "v1", "sessions")) return json(await revokeSessions(env, who.user, null, who.session));
  if (is("DELETE", "v1", "sessions", "*")) return json(await revokeSessions(env, who.user, parts[2], who.session));
  if (is("GET", "v1", "me")) return json(await me(env, who.user));
  if (is("POST", "v1", "me", "sign-ins")) return json({ sign_ins: await link(env, who.user, await body(req)) });
  if (is("DELETE", "v1", "me", "sign-ins", "*")) return json({ sign_ins: await unlink(env, who.user, parts[3]) });
  if (is("DELETE", "v1", "me") && who.web) fail("forbidden", "delete the account on the account page");
  if (is("DELETE", "v1", "me")) {
    await deleteAccount(env, who.user, (await body(req)).confirm);
    return json({}, 202);
  }
  if (is("POST", "v1", "me", "export")) {
    const b = req.headers.get("Content-Length") === "0" ? {} : await body(req).catch(() => ({}));
    return json(await startExport(env, who.user, b.history === true, zoneOf(b.tz_offset, req.cf?.timezone)), 202);
  }
  if (is("GET", "v1", "me", "export")) return json({ exports: await exportsOf(env, who.user) });
  if (is("GET", "v1", "me", "export", "*")) return json(await exportStatus(env, who.user, parts[3]));
  if (is("GET", "v1", "libraries")) {
    if (url.searchParams.get("deleted") === "1") return json({ libraries: await deletedLibraries(env, who.user) });
    return json({ libraries: await libraries(env, who.user) });
  }
  if (is("POST", "v1", "libraries")) {
    const b = await body(req);
    const sealed = b.enc === "x1";
    if (b.enc !== void 0 && b.enc !== "none" && !sealed) fail("bad_request", "enc");
    if (sealed && (!e2ee(env) || !seals)) fail("upgrade_required", "end-to-end encryption isn't available here");
    const name = sealed ? "" : typeof b.name === "string" ? b.name.trim().slice(0, 255) : "";
    if (!name && !sealed || !Number.isSafeInteger(b.format)) fail("bad_request", "name and format");
    if (sealed && b.meta !== void 0 && !(typeof b.meta === "string" && b.meta.length > 0 && b.meta.length <= 8192)) fail("bad_request", "meta");
    const libKeys = sealed && b.keys !== void 0 ? checkLibraryKeys(b.keys) : [];
    if (b.format > P.format) fail("upgrade_required", "the folder's format is newer than the service's");
    const id = newId("l_"), t = now();
    const enc3 = sealed ? "x1" : "none", meta = sealed ? b.meta ?? null : null;
    await env.DB.prepare("INSERT INTO libraries (id, user_id, name, format, enc, meta, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)").bind(id, who.user, name, b.format, enc3, meta, t, t).run();
    if (libKeys.length) await putLibraryKeys(env, id, libKeys);
    return json(library({ id, name, format: b.format, enc: enc3, meta, head: null, created_at: t, updated_at: t, bytes: 0, files: 0 }), 201);
  }
  if (is("POST", "v1", "libraries", "*", "undelete")) return json(await undeleteLibrary(env, who.user, parts[2]));
  if (is("POST", "v1", "libraries", "*", "purge")) return json(await purgeLibrary(env, who.user, parts[2]));
  if (is("GET", "v1", "me", "space")) return json(await space(env, who.user));
  if (is("POST", "v1", "me", "space", "pending", "clear")) return json(await clearPending(env, who.user));
  if (parts[0] === "v1" && parts[1] === "libraries" && parts[2]) return inLibrary(req, env, ctx, who, parts[2], parts.slice(3), url, protocol, seals);
  if (parts[0] === "v1" && parts[1] === "keys") {
    if (!e2ee(env)) fail("not_found", "end-to-end encryption isn't available here");
    if (is("GET", "v1", "keys", "log")) return json(await keyLog(env, who.user, Number(url.searchParams.get("after") ?? 0) || 0));
    if (is("POST", "v1", "keys", "log")) return json(await appendKey(env, who.user, req));
    if (is("GET", "v1", "keys", "boxes")) return json(await keyBoxes(env, who.user));
    if (is("PUT", "v1", "keys", "boxes")) return json(await putKeyBoxes(env, who.user, req));
    if (is("GET", "v1", "keys", "pair")) return json(await account2.listPairs());
    if (is("POST", "v1", "keys", "pair")) return json(pairAnswer(await account2.openPair(newId("p_"), sessionId(who.session))), 201);
    if (is("PUT", "v1", "keys", "pair", "*")) return json(pairAnswer(await account2.postPair(parts[3], (await body(req))?.body, sessionId(who.session))));
    if (is("GET", "v1", "keys", "pair", "*")) return json(pairAnswer(await account2.readPair(parts[3], Number(url.searchParams.get("after") ?? 0) || 0)));
    if (is("DELETE", "v1", "keys", "pair", "*")) {
      await account2.closePair(parts[3], sessionId(who.session));
      return json({});
    }
  }
  if (is("POST", "v1", "objects", "missing")) {
    const b = await body(req);
    const shas = checkShas(b.shas);
    return json({ missing: await account2.missing(shas) });
  }
  if (is("POST", "v1", "objects", "upload")) return upload2(req, env, who, account2);
  if (is("POST", "v1", "objects", "batch")) return batch(env, who, account2, checkShas((await body(req)).shas));
  if (is("PUT", "v1", "objects", "*")) return putObject(req, env, who, account2, parts[2]);
  if (is("GET", "v1", "objects", "*")) return getObject(req, env, who, account2, parts[2]);
  return fail("not_found", `no route ${m} ${url.pathname}`);
}
__name(route, "route");
async function optionalBody(req) {
  const text3 = await req.text();
  if (!text3.trim()) return {};
  try {
    return JSON.parse(text3);
  } catch {
    return fail("bad_request", "the body isn't JSON");
  }
}
__name(optionalBody, "optionalBody");
function checkShas(shas) {
  if (!Array.isArray(shas) || shas.length > P.max_shas_per_request || !shas.every(isSha)) fail("bad_request", `shas: up to ${P.max_shas_per_request} ids`);
  return shas;
}
__name(checkShas, "checkShas");
async function inLibrary(req, env, ctx, who, id, rest, url, protocol, seals) {
  const account2 = env.ACCOUNT.get(env.ACCOUNT.idFromName(who.user));
  const row = await env.DB.prepare("SELECT * FROM libraries WHERE id = ? AND user_id = ? AND deleted_at IS NULL").bind(id, who.user).first();
  if (!row) fail("not_found", "no such library");
  const sealed = row.enc === "x1";
  if (sealed && !seals && !(req.method === "GET" && rest.length === 0)) fail("upgrade_required", "update Quiet to keep syncing this folder");
  const lib = env.LIBRARY.get(env.LIBRARY.idFromName(id));
  const m = req.method, r = rest.join("/");
  if (m === "GET" && r === "") return json(library(row));
  if (m === "PATCH" && r === "" && sealed) {
    const b = await body(req);
    if (!(typeof b.meta === "string" && b.meta.length > 0 && b.meta.length <= 8192)) fail("bad_request", "meta");
    await env.DB.prepare("UPDATE libraries SET meta = ?, updated_at = ? WHERE id = ?").bind(b.meta, now(), id).run();
    return json(library({ ...row, meta: b.meta }));
  }
  if (m === "GET" && r === "keys") return json(await libraryKeys(env, id));
  if (m === "PUT" && r === "keys") return json(await putLibraryKeys(env, id, checkLibraryKeys((await body(req))?.keys)));
  if (m === "POST" && r === "encrypt") {
    if (!e2ee(env) || !seals) fail("upgrade_required", "end-to-end encryption isn't available here");
    if (sealed) fail("bad_request", "this library is encrypted already");
    const b = await body(req);
    const commits = Array.isArray(b.commits) ? b.commits : b.commit ? [b.commit] : [];
    if (!(b.expect === null || isSha(b.expect)) || !commits.length && b.expect !== null || commits.length > 5e3 || !commits.every(isSha)) fail("bad_request", "expect and commits");
    const times = Array.isArray(b.times) && b.times.length === commits.length && b.times.every((x) => Number.isSafeInteger(x)) ? b.times : [];
    if (!(typeof b.meta === "string" && b.meta.length > 0 && b.meta.length <= 8192)) fail("bad_request", "meta");
    const libKeys = checkLibraryKeys(b.keys);
    if (!libKeys.length) fail("bad_request", "keys");
    await putLibraryKeys(env, id, libKeys);
    const res = await lib.encrypt(id, who.user, b.expect, commits, who.device, times);
    if (!res.ok) fail(res.code, res.message, { ...res.missing ? { missing: res.missing } : {}, ...res.code === "head_moved" && res.head ? { head: res.head } : {} });
    const ok = res;
    await env.DB.prepare("UPDATE libraries SET enc = 'x1', meta = ?, name = '', head = ?, seq = ?, updated_at = ? WHERE id = ?").bind(b.meta, ok.head.commit, ok.head.seq, now(), id).run();
    await account2.scheduleGc(who.user, 0, true, true);
    ctx.waitUntil(purgeVersions(env, id));
    return json(ok.head);
  }
  if (m === "PATCH" && r === "") {
    const b = await body(req);
    const name = typeof b.name === "string" ? b.name.trim().slice(0, 255) : "";
    if (!name) fail("bad_request", "name");
    await env.DB.prepare("UPDATE libraries SET name = ?, updated_at = ? WHERE id = ?").bind(name, now(), id).run();
    return json(library({ ...row, name }));
  }
  if (m === "DELETE" && r === "") {
    await deleteLibrary(env, who.user, id);
    return json({});
  }
  if (m === "POST" && r === "history/clear") return json(await clearHistory(env, who.user, id, await optionalBody(req)));
  if (m === "GET" && r === "space/files") return json(await spaceFiles(env, who.user, id, url.searchParams));
  if (m === "GET" && r === "head") return json(await lib.head());
  if (m === "POST" && r === "head") {
    const b = await body(req);
    if (!isSha(b.commit) || !(b.expect === null || isSha(b.expect))) fail("bad_request", "expect and commit");
    return moved(env, ctx, id, await lib.move(id, who.user, b.expect, b.commit, who.device, row.enc));
  }
  if (m === "POST" && r === "commit") {
    const bytes = await requestBytes(req, "a push is at most 32 MB");
    let push, objs;
    try {
      [push, objs] = decodeFramed(bytes);
    } catch {
      return fail("bad_request", "bad framing");
    }
    if (!push || !isSha(push.commit) || !(push.expect === null || isSha(push.expect))) fail("bad_request", "expect and commit");
    await store(env, who, account2, objs, bytes.length);
    return moved(env, ctx, id, await lib.move(id, who.user, push.expect, push.commit, who.device, row.enc));
  }
  if (m === "POST" && r === "changes") {
    const b = await body(req);
    if (!b || !(b.from === null || isSha(b.from)) || !(b.to === void 0 || b.to === null || isSha(b.to))) fail("bad_request", "from and to");
    const budget = Number.isSafeInteger(b.budget) ? Math.min(Math.max(0, b.budget), P.max_inline_bytes) : P.max_inline_bytes;
    return changes(env, who, account2, await lib.head(), b.from, b.to === void 0 ? void 0 : b.to, budget);
  }
  if (m === "POST" && r === "restore") {
    const b = await body(req);
    if (!isSha(b.commit)) fail("bad_request", "commit");
    const res = await lib.restore(id, who.user, b.commit, who.device, who.device_name || "Quiet");
    if (res.ok && "unchanged" in res) return json(res.head);
    if (res.ok) ctx.waitUntil(env.DB.prepare("INSERT INTO audit (user_id, kind, detail, time) VALUES (?, 'restore', ?, ?)").bind(who.user, id, now()).run());
    return moved(env, ctx, id, res);
  }
  if (m === "GET" && r === "log") {
    const before = Number(url.searchParams.get("before") ?? Number.MAX_SAFE_INTEGER);
    const limit = Math.min(500, Math.max(1, Number(url.searchParams.get("limit") ?? 100)));
    return json({ commits: await lib.log(before, limit) });
  }
  if (m === "POST" && r === "history") {
    const path = (await body(req)).path;
    if (typeof path !== "string" || !path || path.length > 4096) fail("bad_request", "path");
    return json({ versions: await lib.history(id, who.user, path) });
  }
  if (m === "GET" && r === "live") {
    if (req.headers.get("Upgrade") !== "websocket") fail("bad_request", "expected a WebSocket");
    const u = new URL(req.url);
    u.searchParams.set("device", who.device);
    u.searchParams.set("session", sessionId(who.session));
    return lib.fetch(new Request(u, req));
  }
  return fail("not_found", `no route ${m} ${url.pathname}`);
}
__name(inLibrary, "inLibrary");
function moved(env, ctx, id, res) {
  if (!res.ok) fail(res.code, res.message, { ...res.missing ? { missing: res.missing } : {}, ...res.retry_after ? { retry_after: res.retry_after } : {}, ...res.code === "head_moved" && res.head ? { head: res.head } : {} });
  const ok = res;
  ctx.waitUntil(index(env, id, ok));
  return json(ok.head);
}
__name(moved, "moved");
async function index(env, lib, m) {
  const { head } = m;
  await env.DB.prepare("UPDATE libraries SET head = ?, seq = ?, bytes = ?, files = ?, updated_at = ? WHERE id = ? AND seq < ?").bind(head.commit, head.seq, m.bytes, m.files, now(), lib, head.seq).run();
}
__name(index, "index");
var e2ee = /* @__PURE__ */ __name((env) => e2eeMode(env) !== "off", "e2ee");
async function migratingRoom(env, user) {
  const r = await env.DB.prepare(`SELECT COALESCE(SUM(l.bytes), 0) AS bytes, COALESCE(SUM(l.files), 0) AS files FROM libraries l WHERE l.user_id = ? AND l.deleted_at IS NULL AND l.enc = 'none'
      AND EXISTS (SELECT 1 FROM library_keys k WHERE k.library_id = l.id AND k.created_at > ?)`).bind(user, now() - 7 * DAY_MS).first();
  return r ? Math.ceil(r.bytes * 1.1) + r.files * 32 * 1024 : 0;
}
__name(migratingRoom, "migratingRoom");
var DAY_MS = 864e5;
async function full(account2, who) {
  await account2.refused(who.user);
  fail("quota_exceeded", "the account's space is full");
}
__name(full, "full");
async function putObject(req, env, who, account2, sha) {
  const kind = req.headers.get(P.headers.object);
  if (!isSha(sha) || !isKind(kind)) fail("bad_request", `an object id and ${P.headers.object}`);
  const len = Number(req.headers.get("Content-Length") ?? 0);
  if (len > P.max_request_bytes) fail("too_large", "an object is at most 32 MB");
  const bytes = new Uint8Array(await req.arrayBuffer());
  if (bytes.length > P.max_request_bytes) fail("too_large", "an object is at most 32 MB");
  if (!await acceptable(kind, sha, bytes, e2ee(env))) fail("bad_object", "the object doesn't match its id");
  if (!await account2.take("upload", bytes.length, P.upload_bytes_per_hour, 36e5)) fail("rate_limited", "uploading too much at once", { retry_after: 60 });
  if (kind === "blob" && bytes.length > INLINE_BLOB) {
    if (!await account2.reserve(sha, bytes.length) && !await account2.reserve(sha, bytes.length, await migratingRoom(env, who.user))) await full(account2, who);
    try {
      await env.OBJECTS.put(blobKey(who.user, sha), bytes);
    } catch (e) {
      await account2.release(sha);
      throw e;
    }
    await account2.stored(sha);
  } else if (bytes.length > 4 * 1024 * 1024) {
    fail("too_large", "a tree, commit or chunk list is at most 4 MB");
  } else if (!await account2.putSmall(sha, kind, bytes.buffer) && !await account2.putSmall(sha, kind, bytes.buffer, await migratingRoom(env, who.user))) {
    await full(account2, who);
  }
  return json({});
}
__name(putObject, "putObject");
async function getObject(req, env, who, account2, sha) {
  if (!isSha(sha)) fail("bad_request", "an object id");
  const [hit] = await account2.getSmall([sha]);
  if (hit) return new Response(hit.bytes, { headers: { [P.headers.object]: hit.kind, "Content-Type": "application/octet-stream", "Cache-Control": "private, max-age=31536000, immutable" } });
  const o = await env.OBJECTS.get(blobKey(who.user, sha));
  if (!o) fail("not_found", "no such object");
  return new Response(o.body, { headers: { [P.headers.object]: "blob", "Content-Type": "application/octet-stream", "Cache-Control": "private, max-age=31536000, immutable" } });
}
__name(getObject, "getObject");
async function batch(env, who, account2, shas) {
  const small = new Map((await account2.getSmall(shas)).map((o) => [o.sha, [o.kind, new Uint8Array(o.bytes)]]));
  const blobs = shas.filter((s) => !small.has(s)).slice(0, 32);
  const heads = new Map(blobs.map((s) => [s, env.OBJECTS.get(blobKey(who.user, s)).catch(() => null)]));
  const take2 = [];
  let size = 0;
  for (const s of shas) {
    const got = small.get(s);
    let item, n;
    if (got) {
      item = [s, got[0], got[1]];
      n = got[1].length;
    } else {
      const h = heads.get(s);
      if (!h) break;
      const o = await h;
      if (!o) continue;
      item = [s, "blob", o];
      n = o.size;
    }
    if (size > 0 && size + n > P.max_batch_bytes) break;
    size += n;
    take2.push(item);
  }
  const taken = new Set(take2.map(([s]) => s));
  for (const [s, h] of heads) if (!taken.has(s)) h.then((o) => o?.body.cancel()).catch(() => {
  });
  const out = await Promise.all(take2.map(async ([s, k, b]) => [s, k, b instanceof Uint8Array ? b : new Uint8Array(await b.arrayBuffer())]));
  return new Response(encodeBatch(out), { headers: { "Content-Type": "application/octet-stream" } });
}
__name(batch, "batch");
async function upload2(req, env, who, account2) {
  const bytes = await requestBytes(req, "an upload is at most 32 MB");
  let objs;
  try {
    objs = decodeBatch(bytes);
  } catch {
    return fail("bad_request", "bad framing");
  }
  await store(env, who, account2, objs, bytes.length);
  return json({});
}
__name(upload2, "upload");
async function requestBytes(req, tooLarge) {
  if (Number(req.headers.get("Content-Length") ?? 0) > P.max_request_bytes) fail("too_large", tooLarge);
  const bytes = new Uint8Array(await req.arrayBuffer());
  if (bytes.length > P.max_request_bytes) fail("too_large", tooLarge);
  return bytes;
}
__name(requestBytes, "requestBytes");
async function store(env, who, account2, objs, size) {
  if (objs.length > P.max_upload_objects) fail("bad_request", `at most ${P.max_upload_objects} objects`);
  for (const [sha, kind, b] of objs) {
    if (!isSha(sha)) fail("bad_request", "an object id");
    if (kind !== "blob" && b.length > 4 * 1024 * 1024) fail("too_large", "a tree, commit or chunk list is at most 4 MB");
    if (!await acceptable(kind, sha, b, e2ee(env))) fail("bad_object", `object ${sha} doesn't match its id`);
  }
  if (!objs.length) return;
  if (!await account2.take("upload", size, P.upload_bytes_per_hour, 36e5)) fail("rate_limited", "uploading too much at once", { retry_after: 60 });
  const list = objs.map(([sha, kind, b]) => ({ sha, kind, size: b.length, ...kind === "blob" && b.length > INLINE_BLOB ? {} : { bytes: b.slice().buffer } }));
  let r = await account2.accept(list);
  if (!r.ok) r = await account2.accept(list, await migratingRoom(env, who.user));
  if (!r.ok) await full(account2, who);
  const blobs = new Map(objs.map(([s, , b]) => [s, b]));
  await Promise.all(r.put.map((s) => env.OBJECTS.put(blobKey(who.user, s), blobs.get(s))));
  if (r.put.length) await account2.storedMany(r.put);
}
__name(store, "store");
async function changes(env, who, account2, head, from, to, budget) {
  return new Response(await pull(env, who.user, account2, head, from, to, budget), { headers: { "Content-Type": "application/octet-stream" } });
}
__name(changes, "changes");
async function purgeVersions(env, id) {
  for (let i = 0; i < 400; i++) {
    const r = await env.DB.prepare("DELETE FROM file_versions WHERE rowid IN (SELECT rowid FROM file_versions WHERE library_id = ? LIMIT 5000)").bind(id).run();
    if (!r.meta.changes) {
      await env.DB.prepare("UPDATE libraries SET plaintext_purged_at = ? WHERE id = ? AND enc = 'x1'").bind(now(), id).run();
      return;
    }
  }
}
__name(purgeVersions, "purgeVersions");
function appAtLeast(app, min) {
  const v = (app ?? "").split("/")[0].split(/[.+-]/).slice(0, 3).map(Number);
  if (v.length < 3 || v.some((n) => !Number.isInteger(n))) return false;
  for (let i = 0; i < 3; i++) if (v[i] !== min[i]) return v[i] > min[i];
  return true;
}
__name(appAtLeast, "appAtLeast");
export {
  Account,
  Blobs,
  Internal,
  Library,
  Limiter,
  appAtLeast,
  index_default as default
};
//# sourceMappingURL=index.js.map
