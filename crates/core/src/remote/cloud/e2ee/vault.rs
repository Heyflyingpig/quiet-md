//! What a device holds to sync one encrypted library: its key at every epoch the device has,
//! the epoch new objects go in, the device's signing key, and whose commits it accepts
//! (cloud-e2ee.md §3.3, §5.2).

use super::keys::{LibraryKey, Opened};
use super::{Error, Result, b64, fail, hex};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub struct Vault {
    pub library: String,
    keys: BTreeMap<u32, LibraryKey>,
    pub current: u32,
    signer: SigningKey,
    /// Signing keys (hex) on the device log → still allowed to make a new head (not revoked).
    /// Empty: only this device's own key is known (a test, or before the log is read).
    signers: HashMap<String, bool>,
}

impl Vault {
    /// `keys`: K_lib for each epoch held; the newest is where new objects go.
    pub fn new(library: &str, keys: &[(u32, [u8; 32])], signer: SigningKey) -> Result<Vault> {
        let keys: BTreeMap<u32, LibraryKey> = keys.iter().map(|(e, k)| (*e, LibraryKey::derive(k, library, *e))).collect();
        let current = *keys.keys().next_back().ok_or_else(|| Error("no key for the library".into()))?;
        Ok(Vault { library: library.into(), keys, current, signer, signers: HashMap::new() })
    }

    /// Who may sign: from the device log ([`super::log::Members`]).
    pub fn with_signers(mut self, m: &super::log::Members) -> Vault {
        self.signers = m.devices.values().map(|d| (d.sign.clone(), d.revoked.is_none())).collect();
        if let Some(r) = &m.recovery { self.signers.insert(r.sign.clone(), true); }
        self
    }

    /// Who may sign, given directly: (Ed25519 key in hex, still allowed to move the head).
    pub fn with_signer_keys(mut self, keys: &[(String, bool)]) -> Vault { self.signers = keys.iter().cloned().collect(); self }

    pub fn now(&self) -> &LibraryKey { &self.keys[&self.current] }

    pub fn key(&self, epoch: u32) -> Result<&LibraryKey> { self.keys.get(&epoch).ok_or_else(|| Error(format!("no key for epoch {epoch} (this device was paired later, or was removed)"))) }

    /// Opens object `id` with the key of the epoch its envelope says.
    pub fn open(&self, id: &str, stored: &[u8]) -> Result<Opened> {
        let h = super::keys::Header::parse(stored)?;
        self.key(h.epoch)?.open_object(id, stored)
    }

    /// `signer` was on the device list and has been removed.
    pub fn removed(&self, signer: &str) -> bool { self.signers.get(signer) == Some(&false) }

    pub fn signer_hex(&self) -> String { hex(self.signer.verifying_key().as_bytes()) }

    /// A commit's signature: over the library, and the commit with `sig` empty.
    pub fn sign(&self, c: &mut SealedCommit) {
        c.signer = self.signer_hex();
        c.sig = String::new();
        c.sig = b64::enc(&self.signer.sign(&signed(&self.library, c)).to_bytes());
    }

    /// The signature holds and its key was on the log; `head`: and is still allowed to move
    /// the head (a revoked device's commits stay readable as history, never as a new head).
    pub fn verify(&self, c: &SealedCommit, head: bool) -> Result<()> {
        let k: [u8; 32] = super::unhex(&c.signer)?.try_into().map_err(|_| Error("a bad signer".into()))?;
        let sig: [u8; 64] = b64::dec(&c.sig)?.try_into().map_err(|_| Error("a bad signature".into()))?;
        let mut bare = c.clone();
        bare.sig = String::new();
        VerifyingKey::from_bytes(&k).map_err(|_| Error("a bad signer".into()))?
            .verify(&signed(&self.library, &bare), &ed25519_dalek::Signature::from_bytes(&sig))
            .map_err(|_| Error("a commit whose signature doesn't hold".into()))?;
        let known = if self.signers.is_empty() { (c.signer == self.signer_hex()).then_some(true) } else { self.signers.get(&c.signer).copied() };
        match known {
            None => fail(UNKNOWN_SIGNER),
            Some(false) if head => fail("a new commit from a removed device"),
            _ => Ok(()),
        }
    }
}

/// A commit whose signer this device's copy of the device list doesn't have (yet: read it again).
pub const UNKNOWN_SIGNER: &str = "a commit signed by a device not on the device list";

fn signed(library: &str, c: &SealedCommit) -> Vec<u8> {
    [b"QX1 commit\0".as_slice(), library.as_bytes(), b"\0", &serde_json::to_vec(c).expect("a commit encodes")].concat()
}

/// An encrypted library's commit (its plaintext, inside the envelope). Field order is the encoding's: keep it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedCommit {
    /// 2.
    pub v: u32,
    /// The root tree's id and epoch.
    pub tree: String,
    pub e: u32,
    pub parent: Option<String>,
    /// The height: the parent's plus one (the first is 1). A device never takes a head lower than one it saw (§5.2).
    pub n: u64,
    pub device: String,
    pub device_name: String,
    pub time: u64,
    pub message: String,
    pub format: u32,
    pub app: String,
    /// Migrating a plain library (§8): the plain commit this one stands for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrated_from: Option<String>,
    pub signer: String,
    pub sig: String,
}

pub const COMMIT_VERSION: u32 = 2;
