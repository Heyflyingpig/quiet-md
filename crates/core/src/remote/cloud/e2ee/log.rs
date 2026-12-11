//! The device log (cloud-e2ee.md §5.3): who may hold the account's keys, append-only,
//! each entry signed by a device already on it (or by the recovery key) and naming the
//! previous one's hash. The service stores it and checks only that an append follows the
//! last entry; every device checks the signatures and remembers the last entry it has
//! seen, so the service can neither forge an entry nor roll the list back or fork it.
//!
//! A key held off the devices (the recovery key, the escrow key) comes onto the log only with its
//! own signature over the entry that names it (`cosig`), bound to the chain by `prev`: a log the
//! service forged can't carry the real key, so recovering with it never trusts a forged
//! beginning (cloud-sec-review 2026-12-10, finding 2). The escrow key, the copy in the system's
//! end-to-end encrypted sync (iCloud Keychain, Block Store), is a recipient of the root keys and
//! may sign only its own device's `AddDevice`; it is turned off whenever a device is removed. The
//! recovery password (optional, §6.4) is the same kind of key, derived from the password, and may
//! sign only `AddDevice` too.

use super::{Error, Result, b64, fail, hex, xwing};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// One entry as stored: its body (JSON, kept as the exact text that was signed) and the signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub body: String,
    pub sig: String,
    /// The new recovery or escrow key's signature over the same body (`Recipient`, see the module doc).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cosig: Option<String>,
}

/// What an entry says. Field order is the encoding's: keep it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    pub seq: u64,
    /// The previous record's [`Record::hash`]; empty for the genesis.
    pub prev: String,
    /// Who signed: an Ed25519 public key in hex.
    pub signer: String,
    /// Milliseconds since 1970, by the signer's clock: for showing.
    pub time: u64,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// The account's first entry, signed by the recovery key's signing key. `check`: the first
    /// root key's [`ark_check`], so a box the service sealed with a key of its own is told apart.
    Genesis { recovery: Recipient, check: String },
    /// A device joins: what it signs with and what boxes are sealed to. Its name is
    /// sealed under the root key (`name`, base64), so the service never reads it.
    AddDevice { device: String, sign: String, xwing: String, name: String },
    Revoke { device: String },
    /// The keys moved to `epoch` (one more than before); `check` is the new root key's
    /// [`ark_check`]: the service can seal any key to a device, only the real one matches.
    Rotate { epoch: u32, check: String },
    /// The recovery key, the escrow key or the password changed (or was turned off: `xwing` empty).
    /// A new recovery or escrow key co-signs the entry ([`Record::cosig`]).
    Recipient { recipient: Recipient },
    /// A device saw `library` at `commit` (height `n`): §5.4's check against a frozen or forked service.
    Seen { library: String, commit: String, n: u64 },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    /// `recovery`, `escrow` or `password`.
    pub kind: String,
    /// The recovery or escrow key's Ed25519 key in hex (empty for the password, which signs nothing, and when turned off).
    pub sign: String,
    /// The X-Wing public key, base64; empty when turned off.
    pub xwing: String,
    /// The password's Argon2id parameters and salt (signed with the entry: a new device reads them
    /// with no key, and the service can't weaken them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<super::recovery::PasswordParams>,
}

impl Record {
    pub fn sign(body: &Body, key: &SigningKey) -> Record {
        let text = serde_json::to_string(body).expect("a log entry encodes");
        let sig = key.sign(&signed(&text));
        Record { body: text, sig: b64::enc(&sig.to_bytes()), cosig: None }
    }

    /// Adds the co-signature of the key a `Recipient` entry brings in.
    pub fn cosign(mut self, key: &SigningKey) -> Record {
        self.cosig = Some(b64::enc(&key.sign(&cosigned(&self.body)).to_bytes()));
        self
    }

    /// SHA-256 over the body and the signature: what the next entry names as `prev`.
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.body.as_bytes());
        h.update([0]);
        h.update(self.sig.as_bytes());
        hex(&h.finalize())
    }

    pub fn body(&self) -> Result<Body> { serde_json::from_str(&self.body).map_err(|e| Error(format!("a log entry that doesn't read: {e}"))) }
}

/// What the log says of a root key: HKDF of it, so it tells nothing of the key, and a key the
/// service sealed to a device in place of the real one doesn't match (cloud-e2ee.md §5.3).
pub fn ark_check(ark: &[u8; 32], epoch: u32) -> String { hex(&*super::hkdf::<16>(ark, b"", format!("quiet/e2ee/1/ark-check/{epoch}").as_bytes())) }

impl Members {
    /// Whether `ark` is epoch `epoch`'s root key as the log says.
    pub fn check_ark(&self, epoch: u32, ark: &[u8; 32]) -> Result<()> {
        match self.checks.get(&epoch) {
            Some(c) if *c == ark_check(ark, epoch) => Ok(()),
            Some(_) => fail(&format!("the root key of epoch {epoch} isn't the one the device log names: not taken")),
            None => fail(&format!("the device log names no root key for epoch {epoch}")),
        }
    }
}

fn signed(text: &str) -> Vec<u8> { [b"QX1 device log\0".as_slice(), text.as_bytes()].concat() }
fn cosigned(text: &str) -> Vec<u8> { [b"QX1 device log cosign\0".as_slice(), text.as_bytes()].concat() }

fn check_sig(hex_key: &str, msg: &[u8], sig_b64: &str) -> Result<()> {
    let sig: [u8; 64] = b64::dec(sig_b64)?.try_into().map_err(|_| Error("a signature of the wrong size".into()))?;
    key(hex_key)?.verify(msg, &ed25519_dalek::Signature::from_bytes(&sig)).map_err(|_| Error("a bad signature".into()))
}

fn key(hex_key: &str) -> Result<VerifyingKey> {
    let b: [u8; 32] = super::unhex(hex_key)?.try_into().map_err(|_| Error("a signing key of the wrong size".into()))?;
    VerifyingKey::from_bytes(&b).map_err(|_| Error("a bad signing key".into()))
}

/// A device on the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub sign: String,
    pub xwing: String,
    pub name: String,
    pub added: u64,
    /// When it was added (ms since 1970, by the signer's clock): for telling two of one name apart.
    pub time: u64,
    /// The entry that revoked it.
    pub revoked: Option<u64>,
    /// Who let it in: `device` (paired), `recovery` (the recovery code), `escrow` (restored from
    /// the system's sync) or `password` (the recovery password): the other devices show the last three.
    pub via: &'static str,
}

/// Who the log says holds the keys, after reading it to the end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Members {
    pub devices: BTreeMap<String, Device>,
    pub recovery: Option<Recipient>,
    pub escrow: Option<Recipient>,
    pub password: Option<Recipient>,
    /// The entry that brought the current recovery key in, and who signed it (a device's key, or
    /// the recovery key itself at the genesis): a removed device that saw the code turns it off.
    pub recovery_by: String,
    pub epoch: u32,
    /// Each epoch's root key check ([`ark_check`]), as the log's signers said it.
    pub checks: BTreeMap<u32, String>,
    pub seen: Vec<(String, String, u64, String)>,
    /// The last entry: its seq and hash (what a device keeps, §5.3).
    pub last: (u64, String),
}

impl Members {
    /// The signing keys allowed to sign the next entry: devices not revoked and the recovery key
    /// for anything, the escrow key only for a device's `AddDevice`.
    fn may_sign(&self, signer: &str, action: &Action) -> bool {
        let on = |r: &Option<Recipient>| r.as_ref().is_some_and(|r| !r.sign.is_empty() && r.sign == signer);
        self.devices.values().any(|d| d.revoked.is_none() && d.sign == signer) || on(&self.recovery)
            || ((on(&self.escrow) || on(&self.password)) && matches!(action, Action::AddDevice { .. }))
    }

    /// What kind of key `signer` is: `recovery`, `escrow`, or a device's (`device`).
    fn via(&self, signer: &str) -> &'static str {
        let is = |r: &Option<Recipient>| r.as_ref().is_some_and(|r| !r.sign.is_empty() && r.sign == signer);
        if is(&self.recovery) { "recovery" } else if is(&self.escrow) { "escrow" } else if is(&self.password) { "password" } else { "device" }
    }

    /// The device a signing key belongs to, if it was on the log and not yet revoked by entry `seq`.
    pub fn signer_at(&self, signer: &str, seq: u64) -> Option<&Device> {
        self.devices.values().find(|d| d.sign == signer && d.added <= seq && d.revoked.is_none_or(|r| r > seq))
    }

    /// The X-Wing keys the root key is boxed to: devices not revoked, the recovery key, the password.
    pub fn recipients(&self) -> Vec<(String, xwing::Public)> {
        let mut out: Vec<(String, xwing::Public)> = vec![];
        let mut add = |name: String, key: &str| { if let Ok(k) = b64::dec(key).and_then(|b| xwing::Public::from_bytes(&b)) { out.push((name, k)) } };
        for d in self.devices.values().filter(|d| d.revoked.is_none()) { add(format!("device:{}", d.id), &d.xwing) }
        if let Some(r) = self.recovery.as_ref().filter(|r| !r.xwing.is_empty()) { add("recovery".into(), &r.xwing) }
        if let Some(r) = self.escrow.as_ref().filter(|r| !r.xwing.is_empty()) { add("escrow".into(), &r.xwing) }
        if let Some(p) = self.password.as_ref().filter(|p| !p.xwing.is_empty()) { add("password".into(), &p.xwing) }
        out
    }
}

/// Reads the log from the genesis, checking every link and signature.
/// - `genesis_signer`: the recovery key's signing key when known (recovering, or the
///   device that set it up), else the genesis is taken as the first device saw it.
/// - `trusted`: the last entry this device saw before: the log must still contain it
///   (no fork) and not end before it (no rollback).
pub fn verify(records: &[Record], genesis_signer: Option<&str>, trusted: Option<&(u64, String)>) -> Result<Members> {
    let mut m = Members::default();
    let mut prev = String::new();
    for (i, r) in records.iter().enumerate() {
        let b = r.body()?;
        if b.seq != i as u64 || b.prev != prev { return fail("the device log's entries don't follow each other") }
        let sig: [u8; 64] = b64::dec(&r.sig)?.try_into().map_err(|_| Error("a signature of the wrong size".into()))?;
        key(&b.signer)?.verify(&signed(&r.body), &ed25519_dalek::Signature::from_bytes(&sig)).map_err(|_| Error(format!("entry {i} of the device log isn't signed by its signer")))?;
        match (&b.action, i) {
            (Action::Genesis { recovery, check }, 0) => {
                if recovery.kind != "recovery" || recovery.sign != b.signer { return fail("the genesis isn't signed by the recovery key") }
                if genesis_signer.is_some_and(|g| g != b.signer) { return fail("the genesis isn't this recovery key's") }
                m.recovery = Some(recovery.clone());
                m.recovery_by = b.signer.clone();
                m.epoch = 1;
                m.checks.insert(1, check.clone());
            }
            (Action::Genesis { .. }, _) => return fail("a second genesis"),
            (_, 0) => return fail("the device log doesn't start with a genesis"),
            (a, _) => {
                if !m.may_sign(&b.signer, a) { return fail(&format!("entry {i} is signed by a key not on the log, or one that may not sign it")) }
                // The first device comes right after the genesis, signed by the recovery key that set the
                // account up: it was there from the start, not let in by a recovery code.
                let via = if i == 1 { "device" } else { m.via(&b.signer) };
                match a {
                    Action::AddDevice { device, sign, xwing, name } => {
                        if m.devices.contains_key(device) { return fail("a device added twice") }
                        key(sign)?;
                        m.devices.insert(device.clone(), Device { id: device.clone(), sign: sign.clone(), xwing: xwing.clone(), name: name.clone(), added: b.seq, time: b.time, revoked: None, via });
                        // An escrow key lets in one device and is spent: it signs nothing more and gets no
                        // new epoch; the device it let in puts a new one in the escrow (cloud-sec-review).
                        if via == "escrow" && let Some(e) = m.escrow.as_mut() { e.sign.clear(); e.xwing.clear(); }
                    }
                    Action::Revoke { device } => match m.devices.get_mut(device) {
                        Some(d) if d.revoked.is_none() => d.revoked = Some(b.seq),
                        _ => return fail("revoking a device that isn't on the log"),
                    },
                    Action::Rotate { epoch, check } => {
                        if *epoch != m.epoch + 1 { return fail("a rotation that skips an epoch") }
                        m.epoch = *epoch;
                        m.checks.insert(*epoch, check.clone());
                    }
                    Action::Recipient { recipient } => {
                        // A key coming in signs for itself; turning one off (all empty) needs no second signature.
                        let off = recipient.sign.is_empty() && recipient.xwing.is_empty();
                        // A password from before it could sign (no signing key) needs none.
                        if !off && !(recipient.kind == "password" && recipient.sign.is_empty()) {
                            let cosig = r.cosig.as_deref().ok_or_else(|| Error(format!("entry {i} brings in a {} key without its signature", recipient.kind)))?;
                            check_sig(&recipient.sign, &cosigned(&r.body), cosig).map_err(|_| Error(format!("entry {i}'s {} key didn't sign it", recipient.kind)))?;
                        }
                        match recipient.kind.as_str() {
                            "recovery" => { m.recovery = Some(recipient.clone()); m.recovery_by = b.signer.clone() }
                            "escrow" => m.escrow = Some(recipient.clone()),
                            "password" => m.password = Some(recipient.clone()),
                            _ => return fail("an unknown recipient"),
                        }
                    }
                    Action::Seen { library, commit, n } => m.seen.push((library.clone(), commit.clone(), *n, b.signer.clone())),
                    Action::Genesis { .. } => unreachable!(),
                }
            }
        }
        prev = r.hash();
        m.last = (b.seq, prev.clone());
    }
    if records.is_empty() { return fail("an empty device log") }
    if let Some((seq, hash)) = trusted {
        match records.get(*seq as usize) {
            None => return fail("the device log is shorter than this device last saw: rolled back"),
            Some(r) if r.hash() != *hash => return fail("the device log isn't the one this device saw: forked"),
            _ => {}
        }
    }
    Ok(m)
}
