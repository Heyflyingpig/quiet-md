//! Pairing a new device (cloud-e2ee.md §6.3). Both ways end in a [`Channel`]: a key the
//! service, which relays every message, can't know.
//!
//! - QR code: the device showing it puts its ephemeral X25519 key and a 16-byte secret in
//!   the code; the scanning one answers with its own key. The secret never passes the
//!   service, so swapping keys in the mailbox gets it nothing.
//! - Typed code (`7-tiger-ocean-lamp`): SPAKE2 over the code; the service gets one online
//!   guess per pairing, and a pairing takes one attempt.
//!
//! - Allow (`Request` / `Answer`): the new device asks, a device with the keys taps 允许. No
//!   secret is shared, so the four digits are what keeps the service out: the newcomer first
//!   commits to its key (a hash), so a service in between can't try keys until the digits match.
//!
//! Either way the newcomer then sends an ML-KEM-768 key and the holder encapsulates to it,
//! the final key mixing both, so a pairing recorded today stays shut against a quantum
//! computer later; and both screens show the same four digits to compare. The digits come from
//! the base key and its transcript only, fixed before ML-KEM: a service in between can't
//! re-encapsulate until they match (cloud-sec-review 2026-12-10, finding 1). The ML-KEM key goes
//! under the base key's MAC and the ciphertext into the channel key, so swapping either only
//! makes the welcome fail to open.

use super::{Error, Result, Secret, b64, fail, hkdf, open, random, seal};
use hmac::{Hmac, Mac};
use ml_kem::{EncodedSizeUser, KemCore, MlKem768, kem::{Decapsulate, Encapsulate}};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

fn mac(key: &[u8; 32], what: &[u8]) -> Vec<u8> {
    let mut m = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key).expect("HMAC takes any key");
    m.update(what);
    m.finalize().into_bytes().to_vec()
}

fn same(a: &[u8], b: &[u8]) -> bool { a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0 }

/// The QR code's contents, on the device that shows it.
pub struct Show { pairing: String, eph: StaticSecret, secret: [u8; 16] }

impl Show {
    pub fn new(pairing: &str) -> Show { Show { pairing: pairing.into(), eph: StaticSecret::from(random::<32>()), secret: random() } }

    /// `quietmd://pair?p=…&k=…&s=…`
    pub fn uri(&self) -> String {
        format!("quietmd://pair?p={}&k={}&s={}", self.pairing, super::hex(PublicKey::from(&self.eph).as_bytes()), super::hex(&self.secret))
    }

    /// The scanner's hello (its key and its confirmation) → the base key.
    pub fn accept(self, hello: &[u8]) -> Result<Base> {
        if hello.len() != 32 + 32 { return fail("a pairing hello of the wrong size") }
        let theirs: [u8; 32] = hello[..32].try_into().expect("32");
        let mine = *PublicKey::from(&self.eph).as_bytes();
        let key = qr_key(&self.pairing, &self.eph, &theirs, &mine, &theirs, &self.secret);
        if !same(&hello[32..], &mac(&key, b"scanner")) { return fail("the other device doesn't know the code's secret") }
        Ok(Base { key, transcript: [mine, theirs].concat() })
    }
}

/// What the scanning device read from the code.
pub struct Scan { pub pairing: String, theirs: [u8; 32], secret: [u8; 16] }

impl Scan {
    pub fn parse(uri: &str) -> Result<Scan> {
        let q = uri.strip_prefix("quietmd://pair?").ok_or_else(|| Error("not a pairing code".into()))?;
        let get = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).ok_or_else(|| Error(format!("the pairing code has no {k}")));
        let pairing = get("p")?.to_string();
        if pairing.is_empty() || pairing.len() > 64 || !pairing.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return fail("a bad pairing id") }
        let theirs = super::unhex(get("k")?)?.try_into().map_err(|_| Error("a bad key in the pairing code".into()))?;
        let secret = super::unhex(get("s")?)?.try_into().map_err(|_| Error("a bad secret in the pairing code".into()))?;
        Ok(Scan { pairing, theirs, secret })
    }

    /// The hello to send (into the mailbox) and the base key.
    pub fn hello(self) -> (Vec<u8>, Base) {
        let eph = StaticSecret::from(random::<32>());
        let mine = *PublicKey::from(&eph).as_bytes();
        let key = qr_key(&self.pairing, &eph, &self.theirs, &self.theirs, &mine, &self.secret);
        let mut hello = mine.to_vec();
        hello.extend_from_slice(&mac(&key, b"scanner"));
        (hello, Base { key, transcript: [self.theirs, mine].concat() })
    }
}

fn qr_key(pairing: &str, eph: &StaticSecret, theirs: &[u8; 32], shown: &[u8; 32], scanned: &[u8; 32], secret: &[u8; 16]) -> Secret {
    let dh = eph.diffie_hellman(&PublicKey::from(*theirs));
    let info = [b"quiet/e2ee/1/pair qr ".as_slice(), pairing.as_bytes(), shown, scanned].concat();
    hkdf::<32>(dh.as_bytes(), secret, &info)
}

/// The new device asking to be let in (`Allow`): its commitment goes first, its key after the holder's.
pub struct Request { pairing: String, eph: StaticSecret }

impl Request {
    pub fn new(pairing: &str) -> (Request, Vec<u8>) {
        let eph = StaticSecret::from(random::<32>());
        let commit = commitment(pairing, PublicKey::from(&eph).as_bytes());
        (Request { pairing: pairing.into(), eph }, commit)
    }
    /// The holder's key → this device's key to reveal, and the base key.
    pub fn reveal(self, holder: &[u8]) -> Result<(Vec<u8>, Base)> {
        let h: [u8; 32] = holder.try_into().map_err(|_| Error("a pairing key of the wrong size".into()))?;
        let mine = *PublicKey::from(&self.eph).as_bytes();
        let key = allow_key(&self.pairing, &self.eph, &h, &mine, &h);
        Ok((mine.to_vec(), Base { key, transcript: [mine, h].concat() }))
    }
}

/// A device with the keys answering a [`Request`].
pub struct Answer { pairing: String, eph: StaticSecret, commit: Vec<u8> }

impl Answer {
    /// The newcomer's commitment → the key to send back.
    pub fn new(pairing: &str, commit: &[u8]) -> Result<(Answer, Vec<u8>)> {
        if commit.len() != 32 { return fail("a pairing request of the wrong size") }
        let eph = StaticSecret::from(random::<32>());
        let mine = PublicKey::from(&eph).as_bytes().to_vec();
        Ok((Answer { pairing: pairing.into(), eph, commit: commit.to_vec() }, mine))
    }
    /// The newcomer's revealed key, checked against its commitment → the base key.
    pub fn finish(self, revealed: &[u8]) -> Result<Base> {
        let n: [u8; 32] = revealed.try_into().map_err(|_| Error("a pairing key of the wrong size".into()))?;
        if !same(&commitment(&self.pairing, &n), &self.commit) { return fail("the other device's key isn't the one it committed to") }
        let mine = *PublicKey::from(&self.eph).as_bytes();
        let key = allow_key(&self.pairing, &self.eph, &n, &n, &mine);
        Ok(Base { key, transcript: [n, mine].concat() })
    }
}

fn commitment(pairing: &str, key: &[u8; 32]) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::new().chain_update(b"quiet/e2ee/1/pair allow commit ").chain_update(pairing.as_bytes()).chain_update(key).finalize().to_vec()
}

fn allow_key(pairing: &str, eph: &StaticSecret, theirs: &[u8; 32], newcomer: &[u8; 32], holder: &[u8; 32]) -> Secret {
    let dh = eph.diffie_hellman(&PublicKey::from(*theirs));
    let info = [b"quiet/e2ee/1/pair allow ".as_slice(), pairing.as_bytes(), newcomer, holder].concat();
    hkdf::<32>(dh.as_bytes(), b"", &info)
}

/// The words a typed code is made of: three from BIP39's English list (33 bits) after the pairing's short number.
pub fn new_code(short: u32) -> String {
    let list = bip39::Language::English.word_list();
    let r = random::<6>();
    let w = |i: usize| list[(u16::from_le_bytes([r[i * 2], r[i * 2 + 1]]) as usize) % 2048];
    format!("{short}-{}-{}-{}", w(0), w(1), w(2))
}

/// A typed code, normalised: lower case, any separators read as `-`.
pub fn normalise_code(code: &str) -> String {
    code.split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '.').filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect::<Vec<_>>().join("-")
}

/// One side of SPAKE2 over a typed code.
pub struct Typed { pairing: String, state: Spake2<Ed25519Group>, mine: Vec<u8> }

impl Typed {
    /// Both devices start the same way; the message goes into the mailbox.
    pub fn start(pairing: &str, code: &str) -> (Typed, Vec<u8>) {
        let (state, msg) = Spake2::<Ed25519Group>::start_symmetric_with_rng(
            &Password::new(normalise_code(code).as_bytes()), &Identity::new(format!("quiet pair {pairing}").as_bytes()), super::Os);
        (Typed { pairing: pairing.into(), state, mine: msg.clone() }, msg)
    }

    /// The other side's message → the base key. A wrong code gives a different key, which the first sealed message shows.
    pub fn finish(self, theirs: &[u8]) -> Result<Base> {
        let k = self.state.finish(theirs).map_err(|_| Error("the pairing message is bad".into()))?;
        let key = hkdf::<32>(&k, self.pairing.as_bytes(), b"quiet/e2ee/1/pair code");
        // Both messages, in an order both sides agree on.
        let (lo, hi) = if self.mine.as_slice() <= theirs { (self.mine.as_slice(), theirs) } else { (theirs, self.mine.as_slice()) };
        Ok(Base { key, transcript: [lo, hi].concat() })
    }
}

/// A key both devices hold, before the ML-KEM step.
pub struct Base { key: Secret, transcript: Vec<u8> }

#[cfg(test)]
impl Base {
    pub(super) fn clone_for_test(&self) -> Base { Base { key: self.key.clone(), transcript: self.transcript.clone() } }
}

type Dk = <MlKem768 as KemCore>::DecapsulationKey;
type Ek = <MlKem768 as KemCore>::EncapsulationKey;

impl Base {
    /// The newcomer's half: an ML-KEM key, MAC'd with the base key (the holder checks it
    /// came from the other end of this pairing). Keep the returned [`Newcomer`].
    pub fn newcomer(self) -> (Vec<u8>, Newcomer) {
        let (dk, ek) = MlKem768::generate(&mut super::Os);
        let ek = ek.as_bytes().to_vec();
        let mut msg = mac(&self.key, &[b"ml-kem ".as_slice(), &ek].concat());
        msg.extend_from_slice(&ek);
        (msg, Newcomer { base: self, dk })
    }

    /// The holder's half: checks the newcomer's key and encapsulates to it → the channel and the reply.
    pub fn holder(self, msg: &[u8]) -> Result<(Channel, Vec<u8>)> {
        if msg.len() != 32 + 1184 { return fail("a pairing key of the wrong size") }
        let (tag, ek) = msg.split_at(32);
        if !same(tag, &mac(&self.key, &[b"ml-kem ".as_slice(), ek].concat())) { return fail("the code doesn't match the other device's") }
        let ek = Ek::from_bytes(&ml_kem::Encoded::<Ek>::try_from(ek).map_err(|_| Error("a bad ML-KEM key".into()))?);
        let (ct, ss) = ek.encapsulate(&mut super::Os).map_err(|_| Error("ML-KEM doesn't encapsulate".into()))?;
        Ok((self.channel(&ss, &ct), ct.to_vec()))
    }

    /// Four digits both screens show (§6.3): different digits mean someone is in between.
    pub fn digits(&self) -> String {
        let d = hkdf::<4>(&*self.key, &self.transcript, b"quiet/e2ee/1/pair digits");
        format!("{:04}", u32::from_le_bytes(*d) % 10_000)
    }

    fn channel(self, ss: &[u8], ct: &[u8]) -> Channel {
        let digits = self.digits();
        let ikm = [self.key.as_slice(), ss].concat();
        let salt = [self.transcript.as_slice(), ct].concat();
        Channel { key: hkdf::<32>(&ikm, &salt, b"quiet/e2ee/1/pair channel"), digits }
    }
}

pub struct Newcomer { base: Base, dk: Dk }

impl Newcomer {
    pub fn finish(self, reply: &[u8]) -> Result<Channel> {
        let ct = ml_kem::Ciphertext::<MlKem768>::try_from(reply).map_err(|_| Error("a bad ML-KEM ciphertext".into()))?;
        let ss = self.dk.decapsulate(&ct).map_err(|_| Error("ML-KEM doesn't open".into()))?;
        Ok(self.base.channel(&ss, reply))
    }
}

/// The finished pairing: what the holder sends the newcomer, sealed.
pub struct Channel { key: Secret, digits: String }

impl Channel {
    /// The base key's digits ([`Base::digits`]), not the channel key's.
    pub fn digits(&self) -> String { self.digits.clone() }

    pub fn seal(&self, plain: &[u8]) -> Vec<u8> { seal(&self.key, b"QX1 pairing", plain) }
    pub fn open(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> { open(&self.key, b"QX1 pairing", sealed) }
}

/// What the holder sends: the root keys of every epoch, the device log's last entry
/// (the newcomer checks the log from the genesis up to it, not trusting the service for
/// it), and the newcomer's `add_device`, signed by the holder.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Welcome {
    pub arks: Vec<(u32, String)>,
    pub log_seq: u64,
    pub log_hash: String,
    pub genesis_signer: String,
    pub add_device: super::log::Record,
    /// The recovery key, when the holder has it (every device can then show it, §6.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
}

impl Welcome {
    pub fn encode(&self) -> Zeroizing<Vec<u8>> { Zeroizing::new(serde_json::to_vec(self).expect("a welcome encodes")) }
    pub fn decode(b: &[u8]) -> Result<Welcome> { serde_json::from_slice(b).map_err(|e| Error(format!("a bad welcome: {e}"))) }
    pub fn ark(&self, epoch: u32) -> Result<Secret> {
        let s = self.arks.iter().find(|(e, _)| *e == epoch).ok_or_else(|| Error("no root key for that epoch".into()))?;
        let b: [u8; 32] = b64::dec(&s.1)?.try_into().map_err(|_| Error("a root key of the wrong size".into()))?;
        Ok(Zeroizing::new(b))
    }
}
