//! Putting the sync server on the person's own Cloudflare account from the app
//! or `quiet sync deploy` (cloud-self-host.md §3.1): with an API token they
//! made on Cloudflare's page (the permissions filled in by [`token_page`]), this
//! talks to Cloudflare's API directly, no Node, no wrangler, no GitHub. It makes
//! (or finds, when run again) the D1 database and the R2 bucket, uploads the
//! server this build carries ([`WORKER`], cloud/selfhost/worker.js) with its
//! bindings, turns on its workers.dev address (and a domain of theirs when
//! asked), waits for it to answer, and hands back the link to connect with.
//! [`upgrade`] uploads this build's server again over one already there.
//!
//! Every step can run again: what exists is used, so a deploy cut short is
//! finished by deploying again.

use super::api;
use super::local::{Connection, query};
use super::super::{Error, Http, Request, Result};
use serde::Deserialize;
use serde_json::{Value, json};

/// The server, built from cloud/api by `npm run build:selfhost` (checked by `npm test`).
pub const WORKER: &str = include_str!("../../../../../cloud/selfhost/worker.js");
pub const API: &str = "https://api.cloudflare.com/client/v4";
const COMPAT_DATE: &str = "2026-08-01";
/// The Durable Object classes, by migration tag, oldest first: a server is brought from its tag to the last.
const DO_MIGRATIONS: &[(&str, &[&str])] = &[("v1", &["Library", "Account", "Limiter", "Blobs"])];
const DO_BINDINGS: &[(&str, &str)] = &[("LIBRARY", "Library"), ("ACCOUNT", "Account"), ("LIMITER", "Limiter"), ("BLOBS", "Blobs")];
/// Regions Durable Objects and D1 take as a location hint.
pub const REGIONS: &[&str] = &["wnam", "enam", "sam", "weur", "eeur", "apac", "oc", "afr", "me"];

/// Cloudflare's page for making a token with what deploying needs, filled in.
pub fn token_page() -> String {
    let groups = json!([
        { "key": "workers_scripts", "type": "edit" },
        { "key": "d1", "type": "edit" },
        { "key": "workers_r2", "type": "edit" },
        { "key": "account_settings", "type": "read" },
        { "key": "workers_routes", "type": "edit" },
        { "key": "zone", "type": "read" },
    ]);
    format!("https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys={}&name={}&accountId=*&zoneId=all", query(&groups.to_string()), query("Quiet Sync"))
}

/// Where files go: `Auto` is R2 when the account has it turned on, else Durable Objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage { Auto, DurableObjects, R2 }

impl Storage {
    pub fn parse(s: &str) -> Option<Storage> { match s { "auto" => Some(Storage::Auto), "do" => Some(Storage::DurableObjects), "r2" => Some(Storage::R2), _ => None } }
}

#[derive(Clone, Debug)]
pub struct Options {
    /// The Worker's name, which is also the start of its address (`<name>.<subdomain>.workers.dev`).
    pub name: String,
    /// One of the token's accounts (its id); None: the first.
    pub account: Option<String>,
    pub storage: Storage,
    /// One of [`REGIONS`]; None: where this computer is ([`region_here`]).
    pub region: Option<String>,
    /// A hostname on a domain in the account (`sync.example.com`), for places workers.dev doesn't reach (mainland China).
    pub domain: Option<String>,
    /// Bytes the person allows themselves; None: under the free plan's ([`default_quota`]).
    pub quota: Option<u64>,
    /// The app's version, which the server reports (and upgrades go by).
    pub version: String,
}

impl Options {
    pub fn new(version: &str) -> Options { Options { name: "quiet-sync".into(), account: None, storage: Storage::Auto, region: None, domain: None, quota: None, version: version.into() } }
}

/// The steps, for a progress list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step { Account, Database, Storage, Upload, Address, Waiting }

impl Step {
    pub const ALL: [Step; 6] = [Step::Account, Step::Database, Step::Storage, Step::Upload, Step::Address, Step::Waiting];
}

/// What a deploy made.
#[derive(Clone, Debug)]
pub struct Deployed {
    pub connection: Connection,
    pub account: String,
    pub name: String,
    /// `do` or `r2`.
    pub storage: String,
    pub region: String,
    /// The workers.dev address (also when a domain was given).
    pub workers_dev: String,
}

/// An account the token reaches.
#[derive(Clone, Debug, Deserialize)]
pub struct Account { pub id: String, pub name: String }

/// Cloudflare's API with one token.
pub struct Cloudflare<'a> { http: &'a dyn Http, token: String }

#[derive(Deserialize)]
struct Envelope { #[serde(default)] success: bool, #[serde(default)] errors: Vec<CfError>, #[serde(default)] result: Value }
#[derive(Deserialize, Debug)]
struct CfError { #[serde(default)] code: i64, #[serde(default)] message: String }

/// A failed call to Cloudflare: its error code (0 when it gave none) and what it said.
#[derive(Debug)]
struct Failed { status: u16, code: i64, message: String }

impl<'a> Cloudflare<'a> {
    pub fn new(http: &'a dyn Http, token: &str) -> Self { Cloudflare { http, token: token.trim().into() } }

    fn raw(&self, method: &str, path: &str, body: Option<(Vec<u8>, String)>) -> Result<std::result::Result<Value, Failed>> {
        let mut headers = vec![("Authorization".into(), format!("Bearer {}", self.token))];
        let body = body.map(|(b, t)| { headers.push(("Content-Type".into(), t)); b });
        let r = self.http.send(Request { method: method.into(), url: format!("{API}{path}"), headers, body })?;
        let e: Envelope = serde_json::from_slice(&r.body).unwrap_or(Envelope { success: false, errors: vec![], result: Value::Null });
        if (200..300).contains(&r.status) && e.success { return Ok(Ok(e.result)) }
        let first = e.errors.into_iter().next();
        Ok(Err(Failed { status: r.status, code: first.as_ref().map_or(0, |x| x.code), message: first.map_or_else(|| format!("HTTP {}", r.status), |x| x.message) }))
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
        self.raw(method, path, body.map(|b| (b.to_string().into_bytes(), "application/json".into())))?.map_err(|f| self.error(path, f))
    }

    fn error(&self, path: &str, f: Failed) -> Error {
        if f.status == 401 || f.code == 10000 || f.code == 9109 { return Error::Auth("Cloudflare didn't accept this token: make a new one with the page Quiet opens".into()) }
        if f.status == 403 { return Error::Other(format!("this token isn't allowed to do that ({path}): make it with the permissions Quiet's link fills in ({})", f.message)) }
        Error::Other(format!("Cloudflare: {} ({path})", f.message))
    }

    /// The accounts the token reaches.
    pub fn accounts(&self) -> Result<Vec<Account>> {
        let v = self.call("GET", "/accounts?per_page=50", None)?;
        let list: Vec<Account> = serde_json::from_value(v).map_err(|e| Error::Other(format!("accounts: {e}")))?;
        if list.is_empty() { return Err(Error::Other("this token reaches no Cloudflare account".into())) }
        Ok(list)
    }

    /// The account's workers.dev subdomain, made (`quiet-<random>`) when it has none yet.
    fn subdomain(&self, acc: &str) -> Result<String> {
        match self.raw("GET", &format!("/accounts/{acc}/workers/subdomain"), None)? {
            Ok(v) if v["subdomain"].as_str().is_some_and(|s| !s.is_empty()) => Ok(v["subdomain"].as_str().unwrap().into()),
            Ok(_) | Err(Failed { status: 404, .. }) | Err(Failed { code: 10007, .. }) => {
                let name = format!("quiet-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                let v = self.call("PUT", &format!("/accounts/{acc}/workers/subdomain"), Some(json!({ "subdomain": name })))?;
                Ok(v["subdomain"].as_str().unwrap_or(&name).into())
            }
            Err(f) => Err(self.error("workers/subdomain", f)),
        }
    }

    /// The D1 database `name` (found, or made in `region`): its id.
    fn database(&self, acc: &str, name: &str, region: &str) -> Result<String> {
        let found = self.call("GET", &format!("/accounts/{acc}/d1/database?name={}", query(name)), None)?;
        if let Some(db) = found.as_array().and_then(|l| l.iter().find(|d| d["name"] == name)) { return Ok(db["uuid"].as_str().unwrap_or_default().into()) }
        let v = self.call("POST", &format!("/accounts/{acc}/d1/database"), Some(json!({ "name": name, "primary_location_hint": region })))?;
        v["uuid"].as_str().map(String::from).ok_or_else(|| Error::Other("Cloudflare made the database but didn't say its id".into()))
    }

    /// One statement on D1 (with the server's tables, once it has run).
    fn sql(&self, acc: &str, db: &str, sql: &str) -> Result<()> { self.call("POST", &format!("/accounts/{acc}/d1/database/{db}/query"), Some(json!({ "sql": sql }))).map(|_| ()) }

    /// Whether R2 is turned on (it needs a payment method on the account).
    fn has_r2(&self, acc: &str) -> Result<bool> {
        match self.raw("GET", &format!("/accounts/{acc}/r2/buckets?per_page=1"), None)? {
            Ok(_) => Ok(true),
            Err(Failed { code: 10042, .. }) | Err(Failed { status: 403, .. }) => Ok(false),
            Err(f) => Err(self.error("r2/buckets", f)),
        }
    }

    fn bucket(&self, acc: &str, name: &str, region: &str) -> Result<()> {
        match self.raw("POST", &format!("/accounts/{acc}/r2/buckets"), Some((json!({ "name": name, "locationHint": region }).to_string().into_bytes(), "application/json".into())))? {
            Ok(_) | Err(Failed { code: 10004, .. }) => Ok(()),
            Err(f) => Err(self.error("r2/buckets", f)),
        }
    }

    /// The script's Durable Object migration tag, None when there is no such script.
    fn script_tag(&self, acc: &str, name: &str) -> Result<Option<Option<String>>> {
        let list = self.call("GET", &format!("/accounts/{acc}/workers/scripts"), None)?;
        Ok(list.as_array().and_then(|l| l.iter().find(|s| s["id"] == name)).map(|s| s["migration_tag"].as_str().filter(|t| !t.is_empty()).map(String::from)))
    }

    /// The script's bindings now (secrets without their values).
    fn bindings(&self, acc: &str, name: &str) -> Result<Vec<Value>> {
        let v = self.call("GET", &format!("/accounts/{acc}/workers/scripts/{name}/settings"), None)?;
        Ok(v["bindings"].as_array().cloned().unwrap_or_default())
    }

    /// Uploads the server as script `name` with `bindings`; secrets already set stay unless given again.
    fn upload(&self, acc: &str, name: &str, bindings: Vec<Value>, tag: Option<&str>) -> Result<()> {
        let mut meta = json!({
            "main_module": "worker.js",
            "compatibility_date": COMPAT_DATE,
            "compatibility_flags": ["nodejs_compat"],
            "bindings": bindings,
            "keep_bindings": ["secret_text"],
            "placement": { "mode": "smart" },
            "observability": { "enabled": false },
        });
        // The Durable Object classes from the script's tag to the last.
        let from = tag.map_or(0, |t| DO_MIGRATIONS.iter().position(|(x, _)| *x == t).map_or(0, |i| i + 1));
        if from < DO_MIGRATIONS.len() {
            let steps: Vec<Value> = DO_MIGRATIONS[from..].iter().map(|(_, c)| json!({ "new_sqlite_classes": c })).collect();
            let mut m = json!({ "new_tag": DO_MIGRATIONS.last().unwrap().0, "steps": steps });
            if let Some(t) = tag { m["old_tag"] = json!(t) }
            meta["migrations"] = m;
        }
        let boundary = format!("quiet{}", uuid::Uuid::new_v4().simple());
        let mut body = Vec::new();
        let mut part = |name: &str, file: Option<&str>, ty: &str, bytes: &[u8]| {
            body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{}\r\nContent-Type: {ty}\r\n\r\n", file.map_or(String::new(), |f| format!("; filename=\"{f}\""))).as_bytes());
            body.extend(bytes);
            body.extend(b"\r\n");
        };
        part("metadata", None, "application/json", meta.to_string().as_bytes());
        part("worker.js", Some("worker.js"), "application/javascript+module", WORKER.as_bytes());
        body.extend(format!("--{boundary}--\r\n").as_bytes());
        self.raw("PUT", &format!("/accounts/{acc}/workers/scripts/{name}"), Some((body, format!("multipart/form-data; boundary={boundary}"))))?.map(|_| ()).map_err(|f| self.error("workers/scripts", f))
    }

    fn enable_workers_dev(&self, acc: &str, name: &str) -> Result<()> {
        self.call("POST", &format!("/accounts/{acc}/workers/scripts/{name}/subdomain"), Some(json!({ "enabled": true, "previews_enabled": false }))).map(|_| ())
    }

    /// `hostname` on the zone of the account it belongs to, served by script `name`.
    fn domain(&self, acc: &str, name: &str, hostname: &str) -> Result<()> {
        let zones = self.call("GET", &format!("/zones?account.id={acc}&per_page=50"), None)?;
        let zone = zones.as_array().and_then(|l| l.iter().filter(|z| z["name"].as_str().is_some_and(|n| hostname == n || hostname.ends_with(&format!(".{n}")))).max_by_key(|z| z["name"].as_str().map_or(0, str::len)).cloned())
            .ok_or_else(|| Error::Other(format!("{hostname} isn't on a domain in this Cloudflare account: add the domain to Cloudflare first, or leave the domain out")))?;
        self.call("PUT", &format!("/accounts/{acc}/workers/domains"), Some(json!({ "hostname": hostname, "zone_id": zone["id"], "service": name, "environment": "production" }))).map(|_| ())
    }
}

/// The free plan's space with room to spare, so nobody is billed by surprise (as the server's own default).
pub fn default_quota(storage: &str) -> u64 { if storage == "r2" { 9 << 30 } else { 4 << 30 } }

/// The country this computer seems to be in (ISO 3166 alpha-2), from Cloudflare's trace (`loc=CN`).
pub fn country_here(http: &dyn Http) -> Option<String> {
    http.send(Request { method: "GET".into(), url: "https://www.cloudflare.com/cdn-cgi/trace".into(), headers: vec![], body: None }).ok()
        .and_then(|r| String::from_utf8(r.body).ok()).and_then(|t| t.lines().find_map(|l| l.strip_prefix("loc=").map(str::to_string)))
}

/// The region nearest this computer; `weur` when it can't tell.
pub fn region_here(http: &dyn Http) -> String { country_here(http).map_or_else(|| "weur".into(), |c| region_of(&c).into()) }

/// Whether `text` (what's on the clipboard) is shaped like a Cloudflare API token: one word of 40 or more
/// letters, digits, `-` and `_`. Only a guess: deploying with it is what tells.
pub fn looks_like_token(text: &str) -> bool {
    let t = text.trim();
    (40..=120).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && t.bytes().any(|b| b.is_ascii_digit()) && t.bytes().any(|b| b.is_ascii_alphabetic())
}

/// The Durable Objects region for a country (ISO 3166 alpha-2).
pub fn region_of(country: &str) -> &'static str {
    match country {
        "US" | "CA" => "enam",
        "MX" | "GT" | "CR" | "PA" => "wnam",
        "BR" | "AR" | "CL" | "CO" | "PE" | "UY" | "PY" | "BO" | "EC" | "VE" => "sam",
        "GB" | "IE" | "FR" | "DE" | "NL" | "BE" | "LU" | "ES" | "PT" | "IT" | "CH" | "AT" | "DK" | "NO" | "SE" | "FI" | "IS" => "weur",
        "PL" | "CZ" | "SK" | "HU" | "RO" | "BG" | "GR" | "UA" | "LT" | "LV" | "EE" | "RS" | "HR" | "SI" | "TR" | "RU" | "BY" | "MD" => "eeur",
        "AU" | "NZ" => "oc",
        "ZA" | "NG" | "KE" | "EG" | "MA" | "GH" | "TZ" | "ET" | "DZ" | "TN" => "afr",
        "AE" | "SA" | "IL" | "QA" | "KW" | "BH" | "OM" | "JO" | "IR" | "IQ" => "me",
        _ => "apac",
    }
}

fn plain(name: &str, text: &str) -> Value { json!({ "type": "plain_text", "name": name, "text": text }) }

/// A key the server goes by: `qk_` and 52 base32 characters (256 random bits).
pub fn new_key() -> String {
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";
    let bytes = [*uuid::Uuid::new_v4().as_bytes(), *uuid::Uuid::new_v4().as_bytes()].concat();
    let (mut out, mut bits, mut v) = (String::from("qk_"), 0u32, 0u32);
    for b in bytes { v = (v << 8) | b as u32; bits += 8; while bits >= 5 { out.push(A[((v >> (bits - 5)) & 31) as usize] as char); bits -= 5 } }
    if bits > 0 { out.push(A[((v << (5 - bits)) & 31) as usize] as char) }
    out.truncate(55);
    out
}

/// Deploys (or deploys again over) the server with `token`; `step` hears each step as it starts.
/// `http` reaches Cloudflare and the new server (the system proxy applies).
pub fn deploy(http: &dyn Http, token: &str, o: &Options, step: &dyn Fn(Step)) -> Result<Deployed> {
    let cf = Cloudflare::new(http, token);
    let name = o.name.trim().to_ascii_lowercase();
    if name.is_empty() || name.len() > 54 || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') || name.starts_with('-') { return Err(Error::Other("the name may have letters, digits and -".into())) }
    step(Step::Account);
    let accounts = cf.accounts()?;
    let acc = match &o.account { Some(id) => accounts.iter().find(|a| &a.id == id).ok_or_else(|| Error::Other("the token doesn't reach that account".into()))?, None => &accounts[0] }.id.clone();
    let sub = cf.subdomain(&acc)?;
    let region = match &o.region { Some(r) if REGIONS.contains(&r.as_str()) => r.clone(), Some(r) => return Err(Error::Other(format!("{r} isn't a region: {}", REGIONS.join(", ")))), None => region_here(http) };

    step(Step::Database);
    // A token made a moment ago reaches /accounts at once but D1 only seconds later (measured 2026-12-11):
    // a refusal here is tried again for half a minute before it counts.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(if cfg!(test) { 0 } else { 30 });
    let db = loop {
        match cf.database(&acc, &name, &region) {
            Err(Error::Auth(_)) if std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_secs(3)),
            r => break r?,
        }
    };

    step(Step::Storage);
    let r2 = match o.storage { Storage::DurableObjects => false, Storage::R2 => true, Storage::Auto => cf.has_r2(&acc)? };
    let bucket = format!("{name}-objects");
    if r2 { cf.bucket(&acc, &bucket, &region)? }
    let storage = if r2 { "r2" } else { "do" };

    step(Step::Upload);
    let key = new_key();
    let tag = cf.script_tag(&acc, &name)?;
    let mut bindings = vec![json!({ "type": "d1", "name": "DB", "id": db })];
    bindings.extend(DO_BINDINGS.iter().map(|(n, c)| json!({ "type": "durable_object_namespace", "name": n, "class_name": c })));
    if r2 { bindings.push(json!({ "type": "r2_bucket", "name": "OBJECTS", "bucket_name": bucket })) }
    bindings.extend([plain("MODE", "selfhost"), plain("SERVER_VERSION", &o.version), plain("LOCATION_HINT", &region), plain("QUOTA_BYTES", &o.quota.unwrap_or_else(|| default_quota(storage)).to_string())]);
    bindings.push(json!({ "type": "secret_text", "name": "QUIET_KEY", "text": key }));
    cf.upload(&acc, &name, bindings, tag.flatten().as_deref())?;

    step(Step::Address);
    cf.enable_workers_dev(&acc, &name)?;
    let workers_dev = format!("https://{name}.{sub}.workers.dev");
    let base = match &o.domain {
        Some(d) if !d.trim().is_empty() => { let d = d.trim().trim_end_matches('.').to_ascii_lowercase(); cf.domain(&acc, &name, &d)?; format!("https://{d}") }
        _ => workers_dev.clone(),
    };

    step(Step::Waiting);
    wait_until_up(http, &base)?;
    // Deployed again over one whose key was changed from an app: the new key is the one that works now.
    let _ = cf.sql(&acc, &db, "DELETE FROM selfhost WHERE k = 'key_hash'");
    Ok(Deployed { connection: Connection { base, secret: key }, account: acc, name, storage: storage.into(), region, workers_dev })
}

/// Asks `base`'s status until it answers as a self-hosted server (a new workers.dev address can take a minute or two).
fn wait_until_up(http: &dyn Http, base: &str) -> Result<api::Status> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(if cfg!(test) { 1 } else { 240 });
    let mut good = 0;
    loop {
        let r = http.send(Request { method: "GET".into(), url: format!("{base}/v1/status"), headers: vec![(api::H_PROTOCOL.into(), api::PROTOCOL.to_string())], body: None });
        // A new address (a custom domain most of all) answers GET /v1/status from some of Cloudflare's edge
        // while a POST still meets a 500 there: up once a wrong key is turned away by the server itself,
        // three times running.
        if let Ok(r) = &r && r.status == 200 && let Ok(s) = serde_json::from_slice::<api::Status>(&r.body) && s.self_hosted() && s.server.as_ref().is_some_and(|x| x.key == "set") {
            if refuses_a_wrong_key(http, base) { good += 1 } else { good = 0 }
            if good >= 3 { return Ok(s) }
        } else { good = 0 }
        if std::time::Instant::now() > until { return Err(Error::Offline(format!("{base} doesn't answer yet; it can take a few minutes for a new address: try connecting again later"))) }
        std::thread::sleep(std::time::Duration::from_millis(if cfg!(test) { 10 } else { 2000 }));
    }
}

/// Whether `POST /v1/auth/pair` with a made-up key reaches the server: its own 401, not the edge's error.
fn refuses_a_wrong_key(http: &dyn Http, base: &str) -> bool {
    let body = serde_json::json!({ "secret": "qk_probe", "device_id": "probe", "device_name": "probe", "platform": "probe" }).to_string().into_bytes();
    let r = http.send(Request { method: "POST".into(), url: format!("{base}/v1/auth/pair"), headers: vec![(api::H_PROTOCOL.into(), api::PROTOCOL.to_string()), ("Content-Type".into(), "application/json".into())], body: Some(body) });
    r.is_ok_and(|r| r.status == 401 && serde_json::from_slice::<Value>(&r.body).is_ok_and(|v| v["error"]["code"] == "unauthorized"))
}

/// Uploads this build's server over script `name` (bindings and the key kept): an upgrade.
pub fn upgrade(http: &dyn Http, token: &str, account: Option<&str>, name: &str, version: &str) -> Result<()> {
    let cf = Cloudflare::new(http, token);
    let accounts = cf.accounts()?;
    for a in accounts.iter().filter(|a| account.is_none_or(|x| x == a.id)) {
        let Some(tag) = cf.script_tag(&a.id, name)? else { continue };
        let mut bindings: Vec<Value> = cf.bindings(&a.id, name)?.into_iter().filter(|b| b["type"] != "secret_text" && b["name"] != "SERVER_VERSION").collect();
        bindings.push(plain("SERVER_VERSION", version));
        return cf.upload(&a.id, name, bindings, tag.as_deref());
    }
    Err(Error::Other(format!("no Worker {name} in the accounts this token reaches")))
}

/// A new key for the server at `base`, made with a Cloudflare token of the account it runs on, for when no
/// device is connected any more and its link is lost (找回): the Worker serving `base` is found (its
/// workers.dev name, or the custom domain's), the key is written to its database as 更换密钥 does, and
/// the link to connect with comes back. The old key and links stop working; connected devices stay so.
pub fn recover(http: &dyn Http, token: &str, base: &str) -> Result<Connection> {
    let cf = Cloudflare::new(http, token);
    let host = super::local::host(base).replace('_', ":");
    let accounts = cf.accounts()?;
    let mut found = None;
    for a in &accounts {
        let name = if let Some(rest) = host.strip_suffix(".workers.dev") {
            // `<name>.<subdomain>.workers.dev`: this account's only when the subdomain is its own
            let Some((name, sub)) = rest.split_once('.') else { continue };
            match cf.raw("GET", &format!("/accounts/{}/workers/subdomain", a.id), None)? { Ok(v) if v["subdomain"] == sub => name.to_string(), _ => continue }
        } else {
            let Ok(list) = cf.call("GET", &format!("/accounts/{}/workers/domains", a.id), None) else { continue };
            match list.as_array().and_then(|l| l.iter().find(|d| d["hostname"].as_str().is_some_and(|h| h.eq_ignore_ascii_case(&host)))).and_then(|d| d["service"].as_str()) { Some(s) => s.to_string(), None => continue }
        };
        if cf.script_tag(&a.id, &name)?.is_none() { continue }
        found = Some((a.id.clone(), name));
        break;
    }
    let Some((acc, name)) = found else { return Err(Error::NotFound(format!("no Worker serving {host} in the Cloudflare account this token reaches: make the token while signed in to the account you deployed with"))) };
    let bindings = cf.bindings(&acc, &name)?;
    if !bindings.iter().any(|b| b["name"] == "MODE" && b["text"] == "selfhost") { return Err(Error::Other(format!("{name} isn't a Quiet sync server"))) }
    let db = bindings.iter().find(|b| b["type"] == "d1" && b["name"] == "DB").and_then(|b| b["id"].as_str().or(b["database_id"].as_str())).map(String::from)
        .ok_or_else(|| Error::Other(format!("{name} has no database (DB)")))?;
    let key = new_key();
    let hash: String = sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), key.as_bytes())).iter().map(|b| format!("{b:02x}")).collect();
    let t = super::now();
    // As the server's 更换密钥 (cloud/api/src/selfhost.ts setKey): the hash only, the key itself never leaves here but in the link.
    cf.sql(&acc, &db, &format!("INSERT OR REPLACE INTO selfhost (k, v) VALUES ('key_hash', '{hash}'), ('key_set_at', '{t}')"))?;
    let _ = cf.sql(&acc, &db, &format!("INSERT INTO audit (user_id, kind, detail, time) VALUES ('u_owner', 'key', 'recovered with Cloudflare', {t})"));
    Ok(Connection { base: base.trim_end_matches('/').to_string(), secret: key })
}

/// The Worker name and account of a server at `base` on workers.dev (`<name>.<sub>.workers.dev`), for upgrading it.
pub fn worker_name(base: &str) -> Option<String> {
    let host = super::local::host(base);
    host.strip_suffix(".workers.dev").and_then(|h| h.split('.').next()).map(String::from)
}

/// Whether the server's version is older than this app's (so [`upgrade`] has something to bring).
pub fn older(server: &str, app: &str) -> bool {
    let v = |s: &str| s.split(['.', '-', '+']).take(3).map(|x| x.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    match (v(server), v(app)) { (Some(a), Some(b)) => a < b, (None, Some(_)) => true, _ => false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::Response;
    use std::sync::Mutex;

    /// Cloudflare's API as far as deploying goes, in memory.
    #[derive(Default)]
    struct FakeCf { calls: Mutex<Vec<(String, String)>>, r2: bool, scripts: Mutex<Vec<(String, Option<String>, Value)>>, dbs: Mutex<Vec<String>>, up: Mutex<bool>, sub: Mutex<bool>, sql: Mutex<Vec<String>> }

    impl Http for FakeCf {
        fn send(&self, req: Request) -> Result<Response> {
            let path = req.url.strip_prefix(API).unwrap_or(&req.url).to_string();
            self.calls.lock().unwrap().push((req.method.clone(), path.clone()));
            let ok = |v: Value| Ok(Response { status: 200, headers: vec![], body: json!({ "success": true, "errors": [], "result": v }).to_string().into_bytes() });
            let fail = |status: u16, code: i64| Ok(Response { status, headers: vec![], body: json!({ "success": false, "errors": [{ "code": code, "message": "no" }], "result": null }).to_string().into_bytes() });
            if req.url.ends_with("/v1/status") {
                if !*self.up.lock().unwrap() { *self.up.lock().unwrap() = true; return Err(Error::Offline("not yet".into())) }
                return Ok(Response { status: 200, headers: vec![], body: json!({ "ok": true, "protocol": 1, "min_protocol": 1, "mode": "selfhost", "server": { "version": "x", "storage": "do", "region": "apac", "key": "set", "quota": 1 } }).to_string().into_bytes() });
            }
            if req.url.ends_with("/v1/auth/pair") { return Ok(Response { status: 401, headers: vec![], body: br#"{"error":{"code":"unauthorized","message":"no"}}"#.to_vec() }) }
            if req.url.contains("cdn-cgi/trace") { return Ok(Response { status: 200, headers: vec![], body: b"fl=1\nloc=CN\n".to_vec() }) }
            assert_eq!(req.headers.iter().find(|(k, _)| k == "Authorization").map(|(_, v)| v.as_str()), Some("Bearer tok"));
            let m = req.method.as_str();
            match (m, path.as_str()) {
                ("GET", "/accounts?per_page=50") => ok(json!([{ "id": "acc1", "name": "Han's Account" }])),
                ("GET", "/accounts/acc1/workers/subdomain") => if *self.sub.lock().unwrap() { ok(json!({ "subdomain": "han" })) } else { fail(404, 10007) },
                ("PUT", "/accounts/acc1/workers/subdomain") => { *self.sub.lock().unwrap() = true; ok(json!({ "subdomain": "han" })) }
                ("GET", "/accounts/acc1/workers/domains") => ok(json!([{ "hostname": "sync.example.com", "service": "quiet-sync", "zone_name": "example.com" }])),
                ("GET", p) if p.starts_with("/accounts/acc1/d1/database?name=") => ok(json!(self.dbs.lock().unwrap().iter().map(|n| json!({ "name": n, "uuid": format!("db-{n}") })).collect::<Vec<_>>())),
                ("POST", "/accounts/acc1/d1/database") => {
                    let b: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                    assert!(b["primary_location_hint"].is_string());
                    let n = b["name"].as_str().unwrap().to_string();
                    self.dbs.lock().unwrap().push(n.clone());
                    ok(json!({ "uuid": format!("db-{n}") }))
                }
                ("POST", p) if p.ends_with("/query") => { self.sql.lock().unwrap().push(serde_json::from_slice::<Value>(req.body.as_deref().unwrap()).unwrap()["sql"].as_str().unwrap().to_string()); ok(json!([])) }
                ("GET", "/accounts/acc1/r2/buckets?per_page=1") => if self.r2 { ok(json!({ "buckets": [] })) } else { fail(403, 10042) },
                ("POST", "/accounts/acc1/r2/buckets") => ok(json!({})),
                ("GET", "/accounts/acc1/workers/scripts") => ok(json!(self.scripts.lock().unwrap().iter().map(|(n, t, _)| json!({ "id": n, "migration_tag": t })).collect::<Vec<_>>())),
                ("GET", p) if p.ends_with("/settings") => ok(json!({ "bindings": self.scripts.lock().unwrap()[0].2["bindings"].as_array().unwrap().iter().map(|b| if b["type"] == "secret_text" { json!({ "type": "secret_text", "name": b["name"] }) } else { b.clone() }).collect::<Vec<_>>() })),
                ("PUT", p) if p.starts_with("/accounts/acc1/workers/scripts/") => {
                    let name = p.rsplit('/').next().unwrap().to_string();
                    let ty = req.headers.iter().find(|(k, _)| k == "Content-Type").unwrap().1.clone();
                    let boundary = ty.split("boundary=").nth(1).unwrap().to_string();
                    let body = String::from_utf8(req.body.unwrap()).unwrap();
                    assert!(body.contains("Quiet's self-hosted sync server"), "the worker goes up");
                    let meta: Value = serde_json::from_str(body.split(&format!("--{boundary}")).nth(1).unwrap().split("\r\n\r\n").nth(1).unwrap().trim_end()).unwrap();
                    let tag = meta["migrations"]["new_tag"].as_str().map(String::from).or_else(|| self.scripts.lock().unwrap().iter().find(|s| s.0 == name).and_then(|s| s.1.clone()));
                    let mut s = self.scripts.lock().unwrap();
                    s.retain(|x| x.0 != name);
                    s.push((name, tag, meta));
                    ok(json!({}))
                }
                ("POST", p) if p.ends_with("/subdomain") => ok(json!({ "enabled": true })),
                _ => panic!("unexpected {m} {path}"),
            }
        }
    }

    #[test]
    fn deploys_from_nothing_on_durable_objects() {
        let cf = FakeCf::default();
        let steps = Mutex::new(vec![]);
        let d = deploy(&cf, "tok", &Options::new("0.2.4"), &|s| steps.lock().unwrap().push(s)).unwrap();
        assert_eq!(*steps.lock().unwrap(), Step::ALL.to_vec());
        assert_eq!(d.connection.base, "https://quiet-sync.han.workers.dev");
        assert!(d.connection.secret.starts_with("qk_") && d.connection.secret.len() == 55);
        assert_eq!((d.storage.as_str(), d.region.as_str()), ("do", "apac"));
        let scripts = cf.scripts.lock().unwrap();
        let meta = &scripts[0].2;
        assert_eq!(meta["migrations"]["new_tag"], "v1");
        assert!(meta["migrations"].get("old_tag").is_none());
        let b = meta["bindings"].as_array().unwrap();
        let by = |n: &str| b.iter().find(|x| x["name"] == n).unwrap().clone();
        assert_eq!(by("DB")["id"], "db-quiet-sync");
        assert_eq!(by("MODE")["text"], "selfhost");
        assert_eq!(by("QUOTA_BYTES")["text"], (4u64 << 30).to_string());
        assert_eq!(by("QUIET_KEY")["text"], d.connection.secret);
        assert_eq!(by("BLOBS")["class_name"], "Blobs");
        assert!(!b.iter().any(|x| x["name"] == "OBJECTS"));
        assert_eq!(meta["placement"]["mode"], "smart");
        // R2 wasn't asked for: no bucket made.
        assert!(!cf.calls.lock().unwrap().iter().any(|(m, p)| m == "POST" && p.contains("r2/buckets")));
    }

    #[test]
    fn deploys_again_over_itself_and_upgrades() {
        let cf = FakeCf { r2: true, ..Default::default() };
        let mut o = Options::new("0.2.4");
        o.region = Some("weur".into());
        let first = deploy(&cf, "tok", &o, &|_| {}).unwrap();
        assert_eq!(first.storage, "r2");
        let second = deploy(&cf, "tok", &o, &|_| {}).unwrap();
        assert_ne!(first.connection.secret, second.connection.secret);
        // One database, made once; the second upload has no migration (the tag is there).
        assert_eq!(cf.dbs.lock().unwrap().len(), 1);
        assert!(cf.scripts.lock().unwrap()[0].2.get("migrations").is_none());
        upgrade(&cf, "tok", None, "quiet-sync", "0.3.0").unwrap();
        let s = cf.scripts.lock().unwrap();
        let b = s[0].2["bindings"].as_array().unwrap();
        assert!(b.iter().any(|x| x["name"] == "SERVER_VERSION" && x["text"] == "0.3.0"));
        assert!(b.iter().any(|x| x["name"] == "OBJECTS" && x["bucket_name"] == "quiet-sync-objects"));
        // The key stays as it was: not sent, kept.
        assert!(!b.iter().any(|x| x["type"] == "secret_text"));
        assert_eq!(s[0].2["keep_bindings"], json!(["secret_text"]));
    }

    #[test]
    fn checks_names_regions_and_versions() {
        let cf = FakeCf::default();
        let mut o = Options::new("1");
        o.name = "Bad name!".into();
        assert!(deploy(&cf, "tok", &o, &|_| {}).is_err());
        o.name = "quiet-sync".into();
        o.region = Some("mars".into());
        assert!(deploy(&cf, "tok", &o, &|_| {}).is_err());
        assert_eq!(region_of("CN"), "apac");
        assert_eq!(region_of("DE"), "weur");
        assert_eq!(region_of("US"), "enam");
        assert!(older("0.2.3", "0.2.4") && !older("0.2.4", "0.2.4") && !older("0.3.0", "0.2.4") && older("button", "0.2.4"));
        assert_eq!(worker_name("https://quiet-sync.han.workers.dev").as_deref(), Some("quiet-sync"));
        assert_eq!(worker_name("https://sync.example.com"), None);
        assert!(token_page().starts_with("https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys="));
        // What the app picks up off the clipboard while Cloudflare's token page is open.
        assert!(looks_like_token("  Yk3Qd9_aZ1x-Pq8wE2rT6uI0oP4sD7fG5hJ1kL9z\n"));
        assert!(!looks_like_token("https://dash.cloudflare.com/profile/api-tokens") && !looks_like_token("hello world") && !looks_like_token(&"a".repeat(45)) && !looks_like_token("Yk3Qd9aZ1x"));
        let k = new_key();
        assert!(k.len() == 55 && k[3..].bytes().all(|c| c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c)));
    }

    #[test]
    fn recovers_a_key_with_the_account_token() {
        let cf = FakeCf::default();
        // nothing deployed: no Worker to find
        assert!(matches!(recover(&cf, "tok", "https://quiet-sync.han.workers.dev"), Err(Error::NotFound(_))));
        let d = deploy(&cf, "tok", &Options::new("0.2.8"), &|_| {}).unwrap();
        cf.sql.lock().unwrap().clear();
        for base in ["https://quiet-sync.han.workers.dev/", "https://SYNC.example.com"] {
            let c = recover(&cf, "tok", base).unwrap();
            assert_eq!(c.base, base.trim_end_matches('/'));
            assert!(c.secret.starts_with("qk_") && c.secret != d.connection.secret);
            let hash: String = sha2::Digest::finalize(sha2::Digest::chain_update(<sha2::Sha256 as sha2::Digest>::new(), c.secret.as_bytes())).iter().map(|b| format!("{b:02x}")).collect();
            let sql = cf.sql.lock().unwrap().clone();
            assert!(sql.iter().any(|q| q.contains(&format!("('key_hash', '{hash}')")) && !q.contains(&c.secret)), "only the key's hash goes to the database");
        }
        // another account's workers.dev address isn't this one's
        assert!(recover(&cf, "tok", "https://quiet-sync.someone.workers.dev").is_err());
    }
}
