//! The recovery key and the optional recovery password (cloud-e2ee.md §6.2, §6.4).
//!
//! The recovery key is shown as a code of 28 Crockford Base32 characters in 7 groups of four
//! (`ABCD-EFGH-…`), the same in every interface language: 128 random bits and a 12-bit check.
//! Its 32 bytes are HKDF of those 128 bits. Codes made before 0.2.10 were 256 random bits shown
//! as 24 BIP39 words (English or Chinese); they are still read, and stand for their bytes as they
//! are. Both a key and a password stand for an X-Wing key pair (a recipient of the root key's
//! boxes, so a device can box a new root key to them without knowing either) and an Ed25519 key
//! (the recovery key's signs the device log's genesis and the devices it adds).

use super::{Error, Result, Secret, fail, hkdf, xwing};
use bip39::{Language, Mnemonic};
use sha2::Digest;
use zeroize::Zeroizing;

/// The recovery key: 32 bytes, and the code they came from when made from one.
#[derive(Clone)]
pub struct RecoveryKey(Secret, Option<Zeroizing<[u8; 16]>>);

/// Crockford's Base32: digits and capitals without I, L, O, U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Characters in a code: 128 bits and a 12-bit check, five bits each.
pub const CODE_LEN: usize = 28;

impl RecoveryKey {
    /// A new recovery key, for showing as a code.
    pub fn generate() -> RecoveryKey { Self::from_code_bytes(super::random::<16>()) }
    /// 32 random bytes, never shown (the escrow key).
    pub fn random() -> RecoveryKey { RecoveryKey(super::secret(), None) }
    pub fn from_bytes(b: [u8; 32]) -> RecoveryKey { RecoveryKey(Zeroizing::new(b), None) }
    #[cfg(test)]
    pub fn from_code_bytes_for_test(c: [u8; 16]) -> RecoveryKey { Self::from_code_bytes(c) }
    fn from_code_bytes(c: [u8; 16]) -> RecoveryKey { RecoveryKey(hkdf::<32>(&c, b"", b"quiet/e2ee/1/recovery/code"), Some(Zeroizing::new(c))) }
    pub fn bytes(&self) -> &[u8; 32] { &self.0 }

    /// The code, `XXXX-XXXX-…` (7 groups); `None` for a key that wasn't made from one (an old
    /// one read from its words, the escrow key).
    pub fn code(&self) -> Option<String> {
        let c = self.1.as_ref()?;
        let check = sha2::Sha256::digest(&c[..]);
        // 128 bits, then the check's first 12: 140 bits, 28 characters.
        let mut bits: Vec<bool> = c.iter().chain(&check[..2]).flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1)).collect();
        bits.truncate(CODE_LEN * 5);
        let chars: Vec<char> = bits.chunks(5).map(|g| ALPHABET[g.iter().fold(0usize, |a, &b| a << 1 | b as usize)] as char).collect();
        Some(chars.chunks(4).map(|g| g.iter().collect::<String>()).collect::<Vec<_>>().join("-"))
    }

    /// The 24 words of a key made before codes (tests; nothing shows them any more).
    pub fn words(&self, chinese: bool) -> Vec<String> {
        let lang = if chinese { Language::SimplifiedChinese } else { Language::English };
        Mnemonic::from_entropy_in(lang, &*self.0).expect("32 bytes make 24 words").words().map(String::from).collect()
    }

    /// Reads a code back: any case, spaces and dashes anywhere, O read as 0 and I, L as 1. A
    /// wrong length, a character not in the code, or a wrong check says which. The 24 words of an
    /// older code are read too, in either list: case, extra spaces, commas and a run of Chinese
    /// characters without spaces are all taken.
    pub fn parse(text: &str) -> Result<RecoveryKey> {
        let compact: String = text.chars().filter(|c| !(c.is_whitespace() || matches!(c, '-' | '–' | '—' | '_' | '.' | ',' | '，'))).collect();
        if compact.chars().all(|c| c.is_ascii_alphanumeric()) && (CODE_LEN - 6..=CODE_LEN + 6).contains(&compact.len()) { return Self::parse_code(&compact) }
        Self::parse_words(text)
    }

    fn parse_code(compact: &str) -> Result<RecoveryKey> {
        if compact.len() != CODE_LEN { return fail(&format!("{} characters, not {CODE_LEN}", compact.len())) }
        let mut bits = Vec::with_capacity(CODE_LEN * 5);
        for (i, c) in compact.chars().enumerate() {
            let c = match c.to_ascii_uppercase() { 'O' => '0', 'I' | 'L' => '1', c => c };
            let Some(v) = ALPHABET.iter().position(|&a| a as char == c) else { return fail(&format!("character {} isn't in the code", i + 1)) };
            bits.extend((0..5).rev().map(|k| v >> k & 1 == 1));
        }
        let byte = |i: usize| bits[i * 8..i * 8 + 8].iter().fold(0u8, |a, &b| a << 1 | b as u8);
        let c: [u8; 16] = std::array::from_fn(byte);
        let check = sha2::Sha256::digest(c);
        let got = bits[128..140].iter().fold(0u16, |a, &b| a << 1 | b as u16);
        if got != (u16::from(check[0]) << 4 | u16::from(check[1]) >> 4) { return fail("a character is wrong: the check doesn't add up") }
        Ok(Self::from_code_bytes(c))
    }

    fn parse_words(text: &str) -> Result<RecoveryKey> {
        let words = split(text);
        if words.len() != 24 { return fail(&format!("{} words, not 24", words.len())) }
        let joined = words.join(" ");
        for lang in [Language::English, Language::SimplifiedChinese] {
            if let Ok(m) = Mnemonic::parse_in_normalized(lang, &joined) {
                let e = m.to_entropy();
                return Ok(Self::from_bytes(e.as_slice().try_into().map_err(|_| Error("not 24 words".into()))?));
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
        fail("not a recovery code")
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
