//! The recovery key and the optional recovery password (cloud-e2ee.md §6.2, §6.4).
//!
//! The recovery key is 256 random bits shown as 24 BIP39 words. Both it and a password
//! stand for an X-Wing key pair (a recipient of the root key's boxes, so a device can
//! box a new root key to them without knowing either) and an Ed25519 key (the recovery
//! key's signs the device log's genesis and the devices it adds).

use super::{Error, Result, Secret, fail, hkdf, xwing};
use bip39::{Language, Mnemonic};
use zeroize::Zeroizing;

/// The recovery key: 32 bytes.
#[derive(Clone)]
pub struct RecoveryKey(Secret);

impl RecoveryKey {
    pub fn generate() -> RecoveryKey { RecoveryKey(super::secret()) }
    pub fn from_bytes(b: [u8; 32]) -> RecoveryKey { RecoveryKey(Zeroizing::new(b)) }
    pub fn bytes(&self) -> &[u8; 32] { &self.0 }

    /// The 24 words, English by default (§15 1: Chinese on request).
    pub fn words(&self, chinese: bool) -> Vec<String> {
        let lang = if chinese { Language::SimplifiedChinese } else { Language::English };
        Mnemonic::from_entropy_in(lang, &*self.0).expect("32 bytes make 24 words").words().map(String::from).collect()
    }

    /// Reads the words back in either list: case, extra spaces, commas and a run of
    /// Chinese characters without spaces are all taken. A word not on the list, or a
    /// wrong checksum, says which.
    pub fn parse(text: &str) -> Result<RecoveryKey> {
        let words = split(text);
        if words.len() != 24 { return fail(&format!("{} words, not 24", words.len())) }
        let joined = words.join(" ");
        for lang in [Language::English, Language::SimplifiedChinese] {
            if let Ok(m) = Mnemonic::parse_in_normalized(lang, &joined) {
                let e = m.to_entropy();
                return Ok(RecoveryKey(Zeroizing::new(e.as_slice().try_into().map_err(|_| Error("not 24 words".into()))?)));
            }
        }
        for lang in [Language::English, Language::SimplifiedChinese] {
            let list = lang.word_list();
            if words.iter().filter(|w| list.contains(&w.as_str())).count() * 2 > words.len() {
                return match words.iter().position(|w| !list.contains(&w.as_str())) {
                    Some(i) => fail(&format!("word {} isn't on the list", i + 1)),
                    None => fail("a word is wrong: the check doesn't add up"),
                };
            }
        }
        fail("not recovery words")
    }

    pub fn recipient(&self) -> xwing::PrivateKey { xwing::PrivateKey::from_seed(&hkdf::<32>(&*self.0, b"", b"quiet/e2ee/1/recovery/recipient")) }
    pub fn signer(&self) -> ed25519_dalek::SigningKey { ed25519_dalek::SigningKey::from_bytes(&hkdf::<32>(&*self.0, b"", b"quiet/e2ee/1/recovery/sign")) }
}

fn split(text: &str) -> Vec<String> {
    let mut out = vec![];
    for w in text.split(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == '、' || c == '-') {
        if w.is_empty() { continue }
        // Chinese words are one character each: a run typed without spaces is that many words.
        if w.chars().all(|c| c as u32 >= 0x3400) { out.extend(w.chars().map(String::from)) } else { out.push(w.to_lowercase()) }
    }
    out
}

/// The password's Argon2id parameters, kept beside its boxes so they can be raised later.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PasswordParams {
    /// KiB of memory.
    pub m: u32,
    pub t: u32,
    pub p: u32,
    #[serde(with = "super::b64::serde_bytes")]
    pub salt: Vec<u8>,
}

impl PasswordParams {
    /// m = 128 MiB, t = 3, p = 1 (§6.4), a fresh salt.
    pub fn new() -> PasswordParams { PasswordParams { m: 128 * 1024, t: 3, p: 1, salt: super::random::<16>().to_vec() } }
}

impl Default for PasswordParams { fn default() -> Self { PasswordParams::new() } }

/// The shortest password taken (§6.4; the interface also asks for zxcvbn ≥ 3).
pub const MIN_PASSWORD: usize = 12;

/// The password's recipient key ([`password_key`]'s).
pub fn password_recipient(password: &str, p: &PasswordParams) -> Result<xwing::PrivateKey> { Ok(password_key(password, p)?.recipient()) }

/// The key a recovery password stands for: Argon2id(password) as a held key's 32 bytes, so it is
/// a recipient of the root keys and signs (only `AddDevice`, see the device log) like the escrow key.
pub fn password_key(password: &str, p: &PasswordParams) -> Result<RecoveryKey> {
    if password.chars().count() < MIN_PASSWORD { return fail("the password is too short") }
    if p.m < 19 * 1024 || p.t < 2 || p.salt.len() < 16 { return fail("parameters weaker than allowed") }
    let params = argon2::Params::new(p.m, p.t, p.p, Some(32)).map_err(|e| Error(format!("Argon2 parameters: {e}")))?;
    let a = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut seed = Zeroizing::new([0u8; 32]);
    a.hash_password_into(password.as_bytes(), &p.salt, &mut *seed).map_err(|e| Error(format!("Argon2: {e}")))?;
    Ok(RecoveryKey::from_bytes(*seed))
}
