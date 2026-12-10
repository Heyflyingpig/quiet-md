//! X-Wing (draft-connolly-cfrg-xwing-kem): ML-KEM-768 and X25519 combined, secure while
//! either holds. What sits on the service for long (the root key boxed to each device,
//! to the recovery key, to the password) is sealed to an X-Wing public key, so a key
//! recorded today stays shut even if X25519 falls to a quantum computer later.
//!
//! Composition only, per the draft: the ML-KEM and X25519 are the `ml-kem` and
//! `x25519-dalek` crates; the combiner is SHA3-256 over both secrets, the X25519
//! ciphertext and public key and the label.

use super::{Error, Result, Secret, fail, hkdf, open, random, seal};
use ml_kem::{B32, EncapsulateDeterministic, EncodedSizeUser, KemCore, MlKem768, kem::Decapsulate};
use sha3::{Digest, Sha3_256, Shake256, digest::{ExtendableOutput, Update, XofReader}};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

const LABEL: &[u8; 6] = b"\\.//^\\";
pub const PK_BYTES: usize = 1184 + 32;
pub const CT_BYTES: usize = 1088 + 32;

type Dk = <MlKem768 as KemCore>::DecapsulationKey;
type Ek = <MlKem768 as KemCore>::EncapsulationKey;

/// A private key: the 32-byte seed everything is expanded from (what is kept).
pub struct PrivateKey { seed: Secret, dk: Dk, sk_x: StaticSecret, pk: Public }

/// The public key: ML-KEM-768's (1184 bytes) and X25519's (32), as the draft lays them out.
#[derive(Clone, PartialEq)]
pub struct Public { ek: Ek, pk_x: PublicKey }

impl PrivateKey {
    pub fn generate() -> PrivateKey { PrivateKey::from_seed(&random::<32>()) }

    /// The draft's key generation: SHAKE256(seed) → d ‖ z for ML-KEM, then X25519's scalar.
    pub fn from_seed(seed: &[u8; 32]) -> PrivateKey {
        let mut x = Shake256::default();
        x.update(seed);
        let mut e = Zeroizing::new([0u8; 96]);
        x.finalize_xof().read(&mut *e);
        let (d, z) = (B32::try_from(&e[0..32]).expect("32"), B32::try_from(&e[32..64]).expect("32"));
        let (dk, ek) = MlKem768::generate_deterministic(&d, &z);
        let sk_x = StaticSecret::from(<[u8; 32]>::try_from(&e[64..96]).expect("32"));
        let pk_x = PublicKey::from(&sk_x);
        PrivateKey { seed: Zeroizing::new(*seed), dk, sk_x, pk: Public { ek, pk_x } }
    }

    pub fn seed(&self) -> &[u8; 32] { &self.seed }
    pub fn public(&self) -> Public { self.pk.clone() }

    pub fn decapsulate(&self, ct: &[u8]) -> Result<Secret> {
        if ct.len() != CT_BYTES { return fail("an X-Wing ciphertext of the wrong size") }
        let ct_m = ml_kem::Ciphertext::<MlKem768>::try_from(&ct[..1088]).map_err(|_| Error("bad ML-KEM ciphertext".into()))?;
        let ss_m = self.dk.decapsulate(&ct_m).map_err(|_| Error("ML-KEM doesn't open".into()))?;
        let ct_x: [u8; 32] = ct[1088..].try_into().expect("32");
        let ss_x = self.sk_x.diffie_hellman(&PublicKey::from(ct_x));
        Ok(combine(&ss_m, ss_x.as_bytes(), &ct_x, self.pk.pk_x.as_bytes()))
    }
}

impl Public {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = self.ek.as_bytes().to_vec();
        v.extend_from_slice(self.pk_x.as_bytes());
        v
    }

    pub fn from_bytes(b: &[u8]) -> Result<Public> {
        if b.len() != PK_BYTES { return fail("an X-Wing public key of the wrong size") }
        let ek = Ek::from_bytes(&ml_kem::Encoded::<Ek>::try_from(&b[..1184]).map_err(|_| Error("bad ML-KEM key".into()))?);
        Ok(Public { ek, pk_x: PublicKey::from(<[u8; 32]>::try_from(&b[1184..]).expect("32")) })
    }

    /// A fresh shared secret and the ciphertext that carries it to the private key's holder.
    pub fn encapsulate(&self) -> (Vec<u8>, Secret) { self.encapsulate_from(&random::<32>(), &random::<32>()) }

    /// [`encapsulate`](Self::encapsulate) from given randomness (the draft's test vectors).
    pub fn encapsulate_from(&self, m: &[u8; 32], ek_x: &[u8; 32]) -> (Vec<u8>, Secret) {
        let (ct_m, ss_m) = self.ek.encapsulate_deterministic(&B32::from(*m)).expect("ML-KEM encapsulates");
        let ek_x = StaticSecret::from(*ek_x);
        let ct_x = PublicKey::from(&ek_x);
        let ss_x = ek_x.diffie_hellman(&self.pk_x);
        let mut ct = ct_m.to_vec();
        ct.extend_from_slice(ct_x.as_bytes());
        (ct, combine(&ss_m, ss_x.as_bytes(), ct_x.as_bytes(), self.pk_x.as_bytes()))
    }

    /// A short fingerprint for logs and the device list (SHA3-256, 16 bytes in hex).
    pub fn fingerprint(&self) -> String { super::hex(&Sha3_256::digest(self.to_bytes())[..16]) }
}

fn combine(ss_m: &[u8], ss_x: &[u8], ct_x: &[u8], pk_x: &[u8]) -> Secret {
    let mut h = Sha3_256::new();
    Digest::update(&mut h, ss_m);
    Digest::update(&mut h, ss_x);
    Digest::update(&mut h, ct_x);
    Digest::update(&mut h, pk_x);
    Digest::update(&mut h, LABEL);
    Zeroizing::new(h.finalize().into())
}

/// Seals `plain` to `to`: `X-Wing ciphertext ‖ nonce ‖ XChaCha20-Poly1305`, the key
/// HKDF'd from the shared secret with `info` (what the box is for) and the recipient bound in.
pub fn seal_to(to: &Public, info: &str, plain: &[u8]) -> Vec<u8> {
    let (ct, ss) = to.encapsulate();
    let key = hkdf::<32>(&*ss, &ct, format!("quiet/e2ee/1/box {info}").as_bytes());
    let mut out = ct;
    out.extend_from_slice(&seal(&key, &to.to_bytes(), plain));
    out
}

/// Opens a [`seal_to`] box with the recipient's private key.
pub fn open_box(me: &PrivateKey, info: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if sealed.len() < CT_BYTES { return fail("a box cut short") }
    let (ct, body) = sealed.split_at(CT_BYTES);
    let ss = me.decapsulate(ct)?;
    let key = hkdf::<32>(&*ss, ct, format!("quiet/e2ee/1/box {info}").as_bytes());
    open(&key, &me.pk.to_bytes(), body)
}
