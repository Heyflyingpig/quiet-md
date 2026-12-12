//! The account's keys on one device (cloud-e2ee.md §6): setting them up once with a recovery
//! key, unlocking them on a device that is on the device log, recovering with the recovery code,
//! pairing a new device, removing one (and rotating the keys past it), and each library's
//! key. The service is reached through [`KeyService`]; what it keeps is signed or sealed, and
//! everything it hands back is checked here: the log by its signatures and against the last
//! entry this device saw, every root key against the check the log names for its epoch.

use super::keys::{new_library_key, unwrap_library_key, wrap_library_key};
use super::log::{Action, Body, Members, Recipient, Record, ark_check, verify};
use super::recovery::RecoveryKey;
use super::vault::Vault;
use super::{Error, Result, Secret, b64, fail, hex, open, seal, xwing};
use crate::remote::cloud::api::{BoxAt, KeyBox, LibraryKey};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// What the service keeps for end-to-end encryption (`/v1/keys/*`, `/v1/libraries/:id/keys`).
/// Server seqs count from 1: a record's is its body's `seq` + 1.
pub trait KeyService {
    fn key_log(&self, after: u64) -> Result<Vec<(u64, String)>>;
    /// Appends right after the last; `Err` when another device appended first.
    fn append_key(&self, seq: u64, body: &str) -> Result<()>;
    fn key_boxes(&self) -> Result<Vec<KeyBox>>;
    fn put_key_boxes(&self, put: &[KeyBox], remove: &[BoxAt]) -> Result<()>;
    fn library_keys(&self, library: &str) -> Result<Vec<LibraryKey>>;
    fn put_library_keys(&self, library: &str, keys: &[LibraryKey]) -> Result<()>;
    fn pair_open(&self) -> Result<String>;
    fn pair_list(&self) -> Result<Vec<String>>;
    fn pair_post(&self, id: &str, body: &str) -> Result<()>;
    fn pair_read(&self, id: &str, after: u64) -> Result<Vec<(u64, String)>>;
    fn pair_close(&self, id: &str) -> Result<()>;
    /// Every end-to-end encrypted library of the account, as the service lists them: a rotation
    /// gives each a key in the new epoch, not only those this device knows of.
    fn encrypted_libraries(&self) -> Result<Vec<String>>;
    /// Signs out the device with this id on the log, wherever it is signed in (§6.6 step 1): what
    /// it could still push after the `revoke` and before anyone writes again can't be told from
    /// what it wrote before. Services with no sign-ins of their own have nothing to do.
    fn sign_out_device(&self, _device: &str) -> Result<()> { Ok(()) }
}

// ------------------------------------------------------------ this device's own keys

/// A device's own keys: what it signs log entries and commits with, and what root key boxes are
/// sealed to. Kept in the Keychain or Keystore ([`DeviceKeys::encode`]), never sent.
pub struct DeviceKeys {
    pub id: String,
    sign: SigningKey,
    seed: Secret,
    xwing: xwing::PrivateKey,
}

#[derive(Serialize, Deserialize)]
struct Stored { id: String, sign: String, xwing: String }

impl DeviceKeys {
    pub fn generate(id: &str) -> DeviceKeys { DeviceKeys::from_parts(id, super::random(), *super::secret()) }

    fn from_parts(id: &str, sign: [u8; 32], seed: [u8; 32]) -> DeviceKeys {
        DeviceKeys { id: id.into(), sign: SigningKey::from_bytes(&sign), xwing: xwing::PrivateKey::from_seed(&seed), seed: Zeroizing::new(seed) }
    }

    /// The secret form, for the Keychain.
    pub fn encode(&self) -> Zeroizing<String> {
        Zeroizing::new(serde_json::to_string(&Stored { id: self.id.clone(), sign: b64::enc(&self.sign.to_bytes()), xwing: b64::enc(&*self.seed) }).expect("keys encode"))
    }

    pub fn decode(s: &str) -> Result<DeviceKeys> {
        let k: Stored = serde_json::from_str(s).map_err(|_| Error("this device's keys don't read".into()))?;
        let a: [u8; 32] = Zeroizing::new(b64::dec(&k.sign)?).as_slice().try_into().map_err(|_| Error("this device's keys don't read".into()))?;
        let b: [u8; 32] = Zeroizing::new(b64::dec(&k.xwing)?).as_slice().try_into().map_err(|_| Error("this device's keys don't read".into()))?;
        Ok(DeviceKeys::from_parts(&k.id, a, b))
    }

    pub fn sign_hex(&self) -> String { hex(self.sign.verifying_key().as_bytes()) }
    pub fn signer(&self) -> SigningKey { self.sign.clone() }
    pub fn public(&self) -> xwing::Public { self.xwing.public() }
    pub fn fingerprint(&self) -> String { self.public().fingerprint() }
}

/// A newcomer's keys as it tells the holder, over the pairing channel.
#[derive(Clone, Serialize, Deserialize)]
struct Joining { id: String, sign: String, xwing: String, name: String }

fn box_info(epoch: u32) -> String { format!("root {epoch}") }
fn name_aad(device: &str) -> Vec<u8> { format!("QX1 device name {device}").into_bytes() }

// ------------------------------------------------------------ the unlocked account

/// The account's keys, open on this device: the device log as checked, and the root key of
/// every epoch this device was given. Never the recovery key: a device that kept it could, once
/// removed, sign itself back in and open every later epoch (cloud-sec-review 2026-12-10, finding 6);
/// it exists only while shown ([`Unlocked::new_recovery_key`]).
pub struct Unlocked {
    pub device: DeviceKeys,
    pub members: Members,
    records: Vec<Record>,
    arks: BTreeMap<u32, Secret>,
}

fn now_ms() -> u64 { crate::remote::cloud::now() }

fn records_of(svc: &dyn KeyService) -> Result<Vec<Record>> {
    let mut out = vec![];
    for (seq, body) in svc.key_log(0)? {
        let r: Record = serde_json::from_str(&body).map_err(|_| Error("a device log entry that doesn't read".into()))?;
        if seq != out.len() as u64 + 1 { return fail("the device log has a gap") }
        out.push(r);
    }
    Ok(out)
}

fn recovery_recipient(rk: &RecoveryKey) -> Recipient { held_recipient("recovery", rk) }

/// An id goes on the log once, ever (a removed device stays there, revoked): a device let in
/// again (removed elsewhere, then paired or recovered) comes in under a new one.
fn unused_id(device: &mut DeviceKeys, members: &Members) {
    if members.devices.contains_key(&device.id) { device.id = format!("{}-{}", device.id, hex(&super::random::<4>())) }
}

/// The id a device signs in under, for its id on the log: a UUID, with `-<suffix>` once it was let
/// in again ([`unused_id`]); the service matches its sessions (a browser's add the tab) from there.
fn signed_in_as(id: &str) -> &str { if id.len() > 36 && id.as_bytes()[36] == b'-' && id[..36].bytes().filter(|&b| b == b'-').count() == 4 { &id[..36] } else { id } }

/// [`unused_id`] before a pairing, read from the log as it stands (the holder checks it again).
fn unused_on_log(svc: &dyn KeyService, mut device: DeviceKeys) -> Result<DeviceKeys> {
    let records = records_of(svc)?;
    if !records.is_empty() { unused_id(&mut device, &verify(&records, None, None)?) }
    Ok(device)
}

/// A key held off the devices (the recovery key, the escrow key) as the log names it.
fn held_recipient(kind: &str, k: &RecoveryKey) -> Recipient {
    Recipient { kind: kind.into(), sign: hex(k.signer().verifying_key().as_bytes()), xwing: b64::enc(&k.recipient().public().to_bytes()), params: None }
}

/// On a new device: the recovery password (§6.4) stands for a held key, its parameters read from the log.
pub fn recover_with_password(svc: &dyn KeyService, password: &str, device: DeviceKeys, name: &str) -> Result<Unlocked> {
    let members = verify(&records_of(svc)?, None, None)?;
    let p = members.password.as_ref().filter(|p| !p.xwing.is_empty()).and_then(|p| p.params.clone()).ok_or_else(|| Error("this account has no recovery password".into()))?;
    let k = super::recovery::password_key(password, &p)?;
    recover(svc, &k, device, name).map_err(|e| if e.0.contains("isn't this account's") { Error("that isn't the recovery password".into()) } else { e })
}

/// The first time, on one device: the account's first root key, the recovery key that signs the
/// genesis, and this device on the log. The recovery key is returned for showing (the CLI prints
/// it) and never kept: the app drops it and offers 导出恢复码 later, which makes a new one.
pub fn setup(svc: &dyn KeyService, device: DeviceKeys, name: &str) -> Result<(Unlocked, RecoveryKey)> {
    if !svc.key_log(0)?.is_empty() { return fail("end-to-end encryption is set up on this account already: unlock it with another device or the recovery key") }
    let rk = RecoveryKey::generate();
    let ark = super::secret();
    let signer = rk.signer();
    let signer_hex = hex(signer.verifying_key().as_bytes());
    let genesis = Record::sign(&Body { seq: 0, prev: String::new(), signer: signer_hex.clone(), time: now_ms(), action: Action::Genesis { recovery: recovery_recipient(&rk), check: ark_check(&ark, 1) } }, &signer);
    let add = Record::sign(&Body { seq: 1, prev: genesis.hash(), signer: signer_hex, time: now_ms(), action: add_device(&device, name, &ark) }, &signer);
    let records = vec![genesis, add];
    let members = verify(&records, None, None)?;
    // Boxes first: a log that names a device whose box isn't there yet would leave it locked.
    svc.put_key_boxes(&[seal_box(&device.public(), 1, &ark), seal_box(&rk.recipient().public(), 1, &ark)], &[])?;
    for (i, r) in records.iter().enumerate() { svc.append_key(i as u64 + 1, &serde_json::to_string(r).expect("a record encodes"))? }
    let arks = BTreeMap::from([(1, ark)]);
    Ok((Unlocked { device, members, records, arks }, rk))
}

fn add_device(d: &DeviceKeys, name: &str, ark: &[u8; 32]) -> Action {
    Action::AddDevice { device: d.id.clone(), sign: d.sign_hex(), xwing: b64::enc(&d.public().to_bytes()), name: b64::enc(&seal(ark, &name_aad(&d.id), name.as_bytes())) }
}

fn seal_box(to: &xwing::Public, epoch: u32, ark: &[u8; 32]) -> KeyBox {
    KeyBox { epoch, recipient: to.fingerprint(), sealed: b64::enc(&xwing::seal_to(to, &box_info(epoch), ark)) }
}

fn open_boxes(svc: &dyn KeyService, me: &xwing::PrivateKey, members: &Members) -> Result<BTreeMap<u32, Secret>> {
    let fp = me.public().fingerprint();
    let mut arks = BTreeMap::new();
    for b in svc.key_boxes()?.into_iter().filter(|b| b.recipient == fp) {
        let k = xwing::open_box(me, &box_info(b.epoch), &b64::dec(&b.sealed)?)?;
        let k: [u8; 32] = k.as_slice().try_into().map_err(|_| Error("a root key of the wrong size".into()))?;
        members.check_ark(b.epoch, &k)?;
        arks.insert(b.epoch, Zeroizing::new(k));
    }
    Ok(arks)
}

/// Opens the keys on a device already on the log. `trusted`: the last log entry this device saw
/// (kept with its keys, after every call): the service can't roll the list back, fork it, or hand
/// a log of its own making to a device that lost track (cloud-sec-review 2026-12-10, finding 4).
pub fn unlock(svc: &dyn KeyService, device: DeviceKeys, trusted: &(u64, String)) -> Result<Unlocked> {
    let records = records_of(svc)?;
    let members = verify(&records, None, Some(trusted))?;
    match members.devices.get(&device.id) {
        Some(d) if d.sign == device.sign_hex() && d.revoked.is_none() => {}
        Some(d) if d.revoked.is_some() => return fail(&format!("{REMOVED}: pair it again or use the recovery key")),
        _ => return fail("this device isn't paired for end-to-end encryption yet"),
    }
    let arks = open_boxes(svc, &device.xwing, &members)?;
    if !arks.contains_key(&members.epoch) { return fail("this device hasn't been given the newest key yet: open Quiet on another device") }
    Ok(Unlocked { device, members, records, arks })
}

/// The recovery code, or the escrow key from the system's sync, on a new (or reinstalled) device: the
/// root keys from that key's boxes, and this device added to the log, signed by it. The log needs
/// no anchor here: a key comes onto it only with its own signature on the entry, so a log that
/// names it as the account's current key is the account's (finding 2).
pub fn recover(svc: &dyn KeyService, rk: &RecoveryKey, device: DeviceKeys, name: &str) -> Result<Unlocked> {
    let records = records_of(svc)?;
    let members = verify(&records, None, None)?;
    let signer = rk.signer();
    let me = hex(signer.verifying_key().as_bytes());
    let named = |r: &Option<Recipient>| r.as_ref().is_some_and(|r| r.sign == me);
    // Words copied with two swapped can pass their checksum (1 in 256) and make another key: refused here.
    if !named(&members.recovery) && !named(&members.escrow) && !named(&members.password) { return fail("that isn't this account's recovery key: check each word and their order, or it was replaced by a newer one") }
    let arks = open_boxes(svc, &rk.recipient(), &members)?;
    if !arks.contains_key(&members.epoch) { return fail("the recovery key hasn't been given the newest key") }
    let mut u = Unlocked { device, members, records, arks };
    unused_id(&mut u.device, &u.members);
    let ark = u.arks[&u.members.epoch].clone();
    let boxes: Vec<KeyBox> = u.arks.iter().map(|(e, k)| seal_box(&u.device.public(), *e, k)).collect();
    svc.put_key_boxes(&boxes, &[])?;
    let action = add_device(&u.device, name, &ark);
    u.append(svc, action, &signer)?;
    Ok(u)
}

impl Unlocked {
    /// The last entry this device has seen: keep it, and pass it to [`unlock`] next time.
    pub fn trusted(&self) -> (u64, String) { self.members.last.clone() }

    pub fn epoch(&self) -> u32 { self.members.epoch }

    /// A device's name on the log (sealed under the root key it was added in).
    pub fn device_name(&self, id: &str) -> Option<String> {
        let d = self.members.devices.get(id)?;
        let sealed = b64::dec(&d.name).ok()?;
        self.arks.values().find_map(|k| open(k, &name_aad(id), &sealed).ok()).and_then(|n| String::from_utf8(n.to_vec()).ok())
    }

    /// Signs and appends one entry after the newest (read first: another device may have added some).
    fn append(&mut self, svc: &dyn KeyService, action: Action, signer: &SigningKey) -> Result<()> { self.append_cosigned(svc, action, signer, None) }

    fn append_cosigned(&mut self, svc: &dyn KeyService, action: Action, signer: &SigningKey, cosigner: Option<&SigningKey>) -> Result<()> {
        if !svc.key_log(self.records.len() as u64)?.is_empty() { self.refresh(svc)? }
        let (seq, prev) = self.members.last.clone();
        let mut r = Record::sign(&Body { seq: seq + 1, prev, signer: hex(signer.verifying_key().as_bytes()), time: now_ms(), action }, signer);
        if let Some(c) = cosigner { r = r.cosign(c) }
        let mut records = self.records.clone();
        records.push(r.clone());
        let members = verify(&records, None, Some(&self.members.last))?;
        svc.append_key(seq + 2, &serde_json::to_string(&r).expect("a record encodes"))?;
        self.records = records;
        self.members = members;
        Ok(())
    }

    /// Reads entries other devices added since (a device paired, one removed, the keys rotated).
    pub fn refresh(&mut self, svc: &dyn KeyService) -> Result<()> {
        let records = records_of(svc)?;
        let members = verify(&records, None, Some(&self.members.last))?;
        if !members.devices.get(&self.device.id).is_some_and(|d| d.revoked.is_none()) { return fail(REMOVED) }
        if members.epoch != self.members.epoch || !self.arks.contains_key(&members.epoch) {
            let arks = open_boxes(svc, &self.device.xwing, &members)?;
            self.arks.extend(arks);
        }
        self.records = records;
        self.members = members;
        Ok(())
    }

    /// A new recovery key, for 导出恢复码: boxed every root key, brought onto the log with its own
    /// signature, the one before turned off. Shown once, never kept: the code shown last is the only one that works.
    pub fn new_recovery_key(&mut self, svc: &dyn KeyService) -> Result<RecoveryKey> {
        let rk = RecoveryKey::generate();
        self.bring_in("recovery", &rk, svc)?;
        Ok(rk)
    }

    /// A new escrow key, for the system's end-to-end encrypted sync (iCloud Keychain, Block
    /// Store): boxed every root key, on the log with its own signature, the one before turned off.
    /// Put it in the escrow only after this returns.
    pub fn new_escrow_key(&mut self, svc: &dyn KeyService) -> Result<RecoveryKey> {
        let k = RecoveryKey::random();
        self.bring_in("escrow", &k, svc)?;
        Ok(k)
    }

    /// Turns the recovery password on or changes it (`Some`, at least [`super::recovery::MIN_PASSWORD`]
    /// characters; the interface asks for zxcvbn ≥ 3 too), or off (`None`). Its parameters go on the log.
    pub fn set_password(&mut self, svc: &dyn KeyService, password: Option<&str>) -> Result<()> {
        let Some(pw) = password else { return self.turn_off(svc, "password") };
        let params = super::recovery::PasswordParams::new();
        let k = super::recovery::password_key(pw, &params)?;
        self.bring_in_with("password", &k, Some(params), svc)
    }

    /// Whether the recovery password is on.
    pub fn has_password(&self) -> bool { self.members.password.as_ref().is_some_and(|p| !p.xwing.is_empty()) }

    fn bring_in(&mut self, kind: &str, k: &RecoveryKey, svc: &dyn KeyService) -> Result<()> { self.bring_in_with(kind, k, None, svc) }

    fn bring_in_with(&mut self, kind: &str, k: &RecoveryKey, params: Option<super::recovery::PasswordParams>, svc: &dyn KeyService) -> Result<()> {
        let old = match kind { "recovery" => self.members.recovery.clone(), "escrow" => self.members.escrow.clone(), _ => self.members.password.clone() };
        let pk = k.recipient().public();
        let boxes: Vec<KeyBox> = self.arks.iter().map(|(e, a)| seal_box(&pk, *e, a)).collect();
        svc.put_key_boxes(&boxes, &[])?;
        let me = self.device.signer();
        self.append_cosigned(svc, Action::Recipient { recipient: Recipient { params, ..held_recipient(kind, k) } }, &me, Some(&k.signer()))?;
        if let Some(old) = old { self.drop_boxes(svc, &old.xwing)? }
        Ok(())
    }

    /// Turns the escrow key off (its copy couldn't be put in the system's sync).
    pub fn turn_off_escrow(&mut self, svc: &dyn KeyService) -> Result<()> { self.turn_off(svc, "escrow") }

    /// Turns the escrow or recovery key off on the log (its boxes go too): it signs nothing and gets no new epoch.
    fn turn_off(&mut self, svc: &dyn KeyService, kind: &str) -> Result<()> {
        let old = match kind { "recovery" => self.members.recovery.clone(), "escrow" => self.members.escrow.clone(), _ => self.members.password.clone() };
        let Some(old) = old.filter(|r| !r.xwing.is_empty()) else { return Ok(()) };
        let me = self.device.signer();
        self.append(svc, Action::Recipient { recipient: Recipient { kind: kind.into(), sign: String::new(), xwing: String::new(), params: None } }, &me)?;
        self.drop_boxes(svc, &old.xwing)
    }

    fn drop_boxes(&self, svc: &dyn KeyService, xwing_b64: &str) -> Result<()> {
        let Ok(fp) = b64::dec(xwing_b64).and_then(|b| xwing::Public::from_bytes(&b)).map(|p| p.fingerprint()) else { return Ok(()) };
        let remove: Vec<BoxAt> = svc.key_boxes()?.into_iter().filter(|b| b.recipient == fp).map(|b| BoxAt { epoch: b.epoch, recipient: b.recipient }).collect();
        if !remove.is_empty() { svc.put_key_boxes(&[], &remove)? }
        Ok(())
    }

    /// Removes a device: it is off the log (its commits are no longer taken as a head), the escrow
    /// key is turned off (the device could have read it from the system's sync; a device that has
    /// an escrow puts a new one in, [`Unlocked::new_escrow_key`]), and so is the recovery key if
    /// this device brought it in (it showed the code); then the root key moves to a new epoch it
    /// never gets, and every encrypted library of the account gets a new key in that epoch, so
    /// nothing written from now on is readable with what it kept (§6.6).
    pub fn revoke(&mut self, svc: &dyn KeyService, device: &str) -> Result<()> {
        if device == self.device.id { return fail("a device can't remove itself: remove it from another one") }
        let gone = self.members.devices.get(device).filter(|d| d.revoked.is_none()).ok_or_else(|| Error("no such device on the list".into()))?.clone();
        // Signed out first, so it pushes nothing more meanwhile; not signed in anywhere (or a service
        // that can't say) is no reason not to remove it.
        // An entry left by a device that was let in again (the same device under a new id, still on the
        // list) isn't that device: its sessions, under the same id, stay signed in.
        let again = self.members.devices.iter().any(|(id, d)| id != device && d.revoked.is_none() && signed_in_as(id) == signed_in_as(device));
        if !again { let _ = svc.sign_out_device(signed_in_as(device)); }
        let me = self.device.signer();
        self.append(svc, Action::Revoke { device: device.into() }, &me)?;
        self.turn_off(svc, "escrow")?;
        if self.members.recovery_by == gone.sign { self.turn_off(svc, "recovery")? }
        self.rotate(svc)?;
        // Its boxes go too (what it kept already, it keeps: the older epochs).
        self.drop_boxes(svc, &gone.xwing)
    }

    /// A new root key for the next epoch, boxed to everyone still on the log, and a new key for
    /// each of the account's encrypted libraries in it (all of them, as the service lists them:
    /// a library left in the old epoch refuses writes, see [`Unlocked::vault`]).
    pub fn rotate(&mut self, svc: &dyn KeyService) -> Result<()> {
        let epoch = self.members.epoch + 1;
        let ark = super::secret();
        let boxes: Vec<KeyBox> = self.members.recipients().iter().map(|(_, pk)| seal_box(pk, epoch, &ark)).collect();
        svc.put_key_boxes(&boxes, &[])?;
        for lib in &svc.encrypted_libraries()? {
            let k = new_library_key();
            svc.put_library_keys(lib, &[LibraryKey { epoch, sealed: b64::enc(&wrap_library_key(&ark, lib, epoch, &k)) }])?;
        }
        let me = self.device.signer();
        self.append(svc, Action::Rotate { epoch, check: ark_check(&ark, epoch) }, &me)?;
        self.arks.insert(epoch, ark);
        Ok(())
    }

    /// A new library's first key (in the current epoch), put on the service.
    pub fn new_library(&self, svc: &dyn KeyService, library: &str) -> Result<Vault> {
        let epoch = self.members.epoch;
        let k = new_library_key();
        svc.put_library_keys(library, &[LibraryKey { epoch, sealed: b64::enc(&wrap_library_key(&self.arks[&epoch], library, epoch, &k)) }])?;
        self.vault(svc, library)
    }

    /// What a sync of `library` needs: its key at every epoch this device holds, and whose commits to take.
    pub fn vault(&self, svc: &dyn KeyService, library: &str) -> Result<Vault> {
        let mut keys = vec![];
        for k in svc.library_keys(library)? {
            // A key of an epoch this device wasn't given: the keys rotated since (read the log
            // again), or this device was removed. Never write on in an older epoch.
            let Some(ark) = self.arks.get(&k.epoch) else { return fail("this device is behind on the folder's keys") };
            keys.push((k.epoch, *unwrap_library_key(ark, library, k.epoch, &b64::dec(&k.sealed)?)?));
        }
        if keys.is_empty() { return fail("this device has no key for that folder") }
        // Only ever write in the log's epoch: a service that keeps the new epoch's key back would
        // have this device go on in one a removed device can read (finding 7).
        if !keys.iter().any(|k| k.0 == self.members.epoch) { return fail("this device is behind on the folder's keys") }
        let v = Vault::new(library, &keys, self.device.signer())?.with_signers(&self.members);
        keys.iter_mut().for_each(|k| zeroize::Zeroize::zeroize(&mut k.1));
        Ok(v)
    }

    /// The library's sealed name for the service (`meta`), and back.
    pub fn seal_name(&self, v: &Vault, name: &str) -> String { b64::enc(&v.now().seal_meta(name.as_bytes())) }
    pub fn open_name(&self, v: &Vault, meta: &str) -> Result<String> {
        let b = b64::dec(meta)?;
        for e in (1..=v.current).rev() {
            if let Ok(k) = v.key(e) && let Ok(n) = k.open_meta(&b) { return String::from_utf8(n.to_vec()).map_err(|_| Error("a folder name that isn't text".into())) }
        }
        fail("the folder's name doesn't open")
    }
}

// ------------------------------------------------------------ pairing (§6.3)

/// What the screens do during a pairing.
pub trait PairUi {
    /// The code to show: a `quietmd://pair?…` URI for a QR code, or the words to type.
    fn show(&self, code: &str);
    /// The four digits both screens show: whether the person says they match.
    fn confirm(&self, digits: &str) -> bool;
    /// The person gave up (checked while waiting).
    fn cancelled(&self) -> bool { false }
    /// While a new device waits for someone to let it in (no other device in the pairing yet): how
    /// often to look, or None to not look for now (the app in the background). Once the other device
    /// answers, the mailbox is read every 400 ms.
    fn pace(&self) -> Option<std::time::Duration> { Some(std::time::Duration::from_millis(2500)) }
}

/// How the holder shows the pairing.
pub enum Hold { Qr, Code }
/// What the newcomer has: the scanned URI, or the typed words.
pub enum Join { Qr(String), Code(String) }

const WAIT_MS: u64 = 10 * 60_000;
/// How the error for this device's keys starts once another device removed it (the log says so):
/// they open nothing new, and `Home` lets them go so the device asks to be let in again.
pub const REMOVED: &str = "this device was removed from end-to-end encryption";

/// One side's view of a pairing mailbox, kept between reads (and between steps, `Asking`).
struct Inbox { id: String, after: u64, mine: &'static str, seen: std::collections::BTreeSet<String> }

impl Inbox {
    fn new(id: &str, mine: &'static str) -> Self { Inbox { id: id.into(), after: 0, mine, seen: Default::default() } }
    fn post(&self, svc: &dyn KeyService, tag: &str, data: &[u8]) -> Result<()> { svc.pair_post(&self.id, &format!("{}{tag}:{}", self.mine, b64::enc(data))) }
    fn refuse(&self, svc: &dyn KeyService) { let _ = svc.pair_post(&self.id, &format!("{}no:", self.mine)); }

    /// Reads once: the other device's message `tag` if it came. The same message twice means a third
    /// party is writing into the mailbox (the service binds it to two sessions, keys.ts): the pairing stops.
    fn take(&mut self, svc: &dyn KeyService, tag: &str) -> Result<Option<Vec<u8>>> {
        let theirs = if self.mine == "h:" { "n:" } else { "h:" };
        for (n, body) in svc.pair_read(&self.id, self.after)? {
            self.after = n;
            let Some(rest) = body.strip_prefix(theirs) else { continue };
            if rest.starts_with("no:") { return fail("the other device stopped the pairing (the digits didn't match, or it was cancelled)") }
            let Some((t, data)) = rest.split_once(':') else { continue };
            if !self.seen.insert(t.to_string()) { self.refuse(svc); return fail("a second answer in one pairing: someone else is in it") }
            if t == tag { return b64::dec(data).map(Some) }
        }
        Ok(None)
    }
}

#[cfg(not(target_family = "wasm"))]
struct Mailbox<'a> { svc: &'a dyn KeyService, ib: Inbox }

#[cfg(not(target_family = "wasm"))]
impl<'a> Mailbox<'a> {
    fn new(svc: &'a dyn KeyService, id: &str, mine: &'static str) -> Self { Mailbox { svc, ib: Inbox::new(id, mine) } }
}

#[cfg(not(target_family = "wasm"))]
impl Mailbox<'_> {
    fn post(&self, tag: &str, data: &[u8]) -> Result<()> { self.ib.post(self.svc, tag, data) }
    fn refuse(&self) { self.ib.refuse(self.svc) }

    /// Waits for the other device's message `tag` ([`Inbox::take`] until it comes).
    fn wait(&mut self, tag: &str, ui: &dyn PairUi) -> Result<Vec<u8>> {
        let start = now_ms();
        loop {
            if let Some(data) = self.ib.take(self.svc, tag)? { return Ok(data) }
            if ui.cancelled() { self.refuse(); return fail("pairing cancelled") }
            if now_ms() - start > WAIT_MS { return fail("the pairing ran out of time") }
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
    }
}

#[cfg(not(target_family = "wasm"))]
/// On a device that has the keys: shows a code, and once the other device has answered and both
/// screens' digits match, puts it on the log and hands it the keys. Returns its device id.
pub fn hold(svc: &dyn KeyService, u: &mut Unlocked, how: Hold, ui: &dyn PairUi) -> Result<String> {
    use super::pair::{Show, Typed, new_code};
    let id = svc.pair_open()?;
    let mut mb = Mailbox::new(svc, &id, "h:");
    let out = (|| {
        let base = match how {
            Hold::Qr => {
                let show = Show::new(&id);
                ui.show(&show.uri());
                let hello = mb.wait("hello", ui)?;
                show.accept(&hello)?
            }
            Hold::Code => {
                let code = new_code(4);
                ui.show(&code);
                let (t, msg) = Typed::start(&id, &code);
                let theirs = mb.wait("spake", ui)?;
                mb.post("spake", &msg)?;
                t.finish(&theirs)?
            }
        };
        welcome_in(svc, u, &mut mb, base, ui)
    })();
    // On success the newcomer closes the mailbox once it has read the welcome; else it goes now.
    if out.is_err() { let _ = svc.pair_close(&id); }
    out
}

#[cfg(not(target_family = "wasm"))]
/// The holder's side once both have the base key: the ML-KEM step, the digits, the newcomer on the log, the keys sent.
fn welcome_in(svc: &dyn KeyService, u: &mut Unlocked, mb: &mut Mailbox, base: super::pair::Base, ui: &dyn PairUi) -> Result<String> {
    {
        let kem = mb.wait("kem", ui)?;
        let (ch, reply) = base.holder(&kem)?;
        mb.post("reply", &reply)?;
        if !ui.confirm(&ch.digits()) { mb.refuse(); return fail("the digits didn't match: nothing was shared") }
        let j: Joining = serde_json::from_slice(&ch.open(&mb.wait("device", ui)?)?).map_err(|_| Error("the other device's keys don't read".into()))?;
        let pk = xwing::Public::from_bytes(&b64::dec(&j.xwing)?)?;
        if u.members.devices.contains_key(&j.id) { return fail("that device is on the list already") }
        let ark = u.arks[&u.members.epoch].clone();
        let boxes: Vec<KeyBox> = u.arks.iter().map(|(e, k)| seal_box(&pk, *e, k)).collect();
        svc.put_key_boxes(&boxes, &[])?;
        let action = Action::AddDevice { device: j.id.clone(), sign: j.sign.clone(), xwing: j.xwing.clone(), name: b64::enc(&seal(&ark, &name_aad(&j.id), j.name.as_bytes())) };
        let me = u.device.signer();
        u.append(svc, action, &me)?;
        let w = super::pair::Welcome {
            arks: u.arks.iter().map(|(e, k)| (*e, b64::enc(&**k))).collect(),
            log_seq: u.members.last.0,
            log_hash: u.members.last.1.clone(),
            genesis_signer: u.records[0].body()?.signer,
            add_device: u.records.last().expect("just appended").clone(),
        };
        mb.post("welcome", &ch.seal(&w.encode()))?;
        Ok(j.id)
    }
}

/// The new devices asking to be let in (`request`), to show 允许 for.
pub fn pending(svc: &dyn KeyService) -> Result<Vec<String>> {
    let mut out = vec![];
    for id in svc.pair_list()? {
        if svc.pair_read(&id, 0)?.iter().any(|(_, b)| b.starts_with("n:commit:")) { out.push(id) }
    }
    Ok(out)
}

#[cfg(not(target_family = "wasm"))]
/// On a device with the keys: lets in the new device asking in pairing `id`, once both screens' digits match.
pub fn allow(svc: &dyn KeyService, u: &mut Unlocked, id: &str, ui: &dyn PairUi) -> Result<String> {
    let mut mb = Mailbox::new(svc, id, "h:");
    let out = (|| {
        let commit = mb.wait("commit", ui)?;
        let (ans, mine) = super::pair::Answer::new(id, &commit)?;
        mb.post("key", &mine)?;
        let base = ans.finish(&mb.wait("reveal", ui)?)?;
        welcome_in(svc, u, &mut mb, base, ui)
    })();
    if out.is_err() { let _ = svc.pair_close(id); }
    out
}

#[cfg(not(target_family = "wasm"))]
/// On the new device: asks the account's devices to let it in (they show 允许 and four digits) and
/// waits until one does ([`Asking`], step after step).
pub fn request(svc: &dyn KeyService, device: DeviceKeys, name: &str, ui: &dyn PairUi) -> Result<Unlocked> {
    let mut a = Asking::start(svc, device, name)?;
    let out = (|| loop {
        match a.step(svc)? {
            Asked::Done(u) => return Ok(u),
            Asked::Digits(d) => { let yes = ui.confirm(&d); a.confirm(svc, yes)?; continue }
            Asked::Waiting => {}
        }
        // Nobody in the pairing yet: as often as the app says (not at all in the background); then every 400 ms.
        // The wait is cut short when cancelled: the request closes at once, not after the wait, or a device that
        // got its keys another way meanwhile (a recovery code) finds its own request still open and shows it as
        // a new device asking.
        loop {
            if ui.cancelled() { a.refuse(svc); return fail("pairing cancelled") }
            let pace = if a.unanswered() { ui.pace() } else { Some(std::time::Duration::from_millis(400)) };
            let until = std::time::Instant::now() + pace.unwrap_or(std::time::Duration::from_secs(1));
            while let Some(left) = until.checked_duration_since(std::time::Instant::now()).filter(|d| !d.is_zero()) {
                if ui.cancelled() { a.refuse(svc); return fail("pairing cancelled") }
                std::thread::sleep(left.min(std::time::Duration::from_millis(100)));
            }
            if pace.is_some() { break }
        }
    })();
    let _ = svc.pair_close(&a.ib.id);
    out
}

/// The new device's side of 允许 one step at a time, for where nothing may block (the browser):
/// [`Asking::start`] opens the request, [`Asking::step`] reads the mailbox once and goes as far as
/// it can, [`Asking::confirm`] answers the digits. The same messages and checks as [`request`],
/// which loops on it: its keys go to the other device only after a yes, a `no:` or the same message
/// twice ends it, and it runs out after `WAIT_MS`.
pub struct Asking { ib: Inbox, start: u64, device: Option<DeviceKeys>, name: String, stage: Stage }

enum Stage { Key(super::pair::Request), Reply(super::pair::Newcomer), Digits(super::pair::Channel), Welcome(super::pair::Channel), Over }

/// Where a request stands after a step.
pub enum Asked {
    /// Waiting for a device with the keys (to tap 允许, then to answer).
    Waiting,
    /// The four digits to show beside the other device's; answer with [`Asking::confirm`].
    Digits(String),
    /// Let in: keep it (`Home::keep_unlocked`).
    Done(Unlocked),
}

impl Asking {
    pub fn start(svc: &dyn KeyService, device: DeviceKeys, name: &str) -> Result<Asking> {
        let device = unused_on_log(svc, device)?;
        let id = svc.pair_open()?;
        let (req, commit) = super::pair::Request::new(&id);
        let a = Asking { ib: Inbox::new(&id, "n:"), start: now_ms(), device: Some(device), name: name.into(), stage: Stage::Key(req) };
        if let Err(e) = a.ib.post(svc, "commit", &commit) { let _ = svc.pair_close(&id); return Err(e) }
        Ok(a)
    }

    /// The pairing's id: what the devices with the keys list (`pending`), and the QR code carries.
    pub fn id(&self) -> &str { &self.ib.id }

    /// Whether a device with the keys hasn't answered yet (only someone tapping 允许 moves it on).
    pub fn unanswered(&self) -> bool { matches!(self.stage, Stage::Key(_)) }

    /// Tells the other device it's off (the digits didn't match, the person gave up) and closes the mailbox.
    pub fn refuse(&mut self, svc: &dyn KeyService) {
        self.ib.refuse(svc);
        let _ = svc.pair_close(&self.ib.id);
        self.stage = Stage::Over;
    }

    /// Reads what came since the last step and goes on as far as it can. An error ends the pairing.
    pub fn step(&mut self, svc: &dyn KeyService) -> Result<Asked> {
        // Whatever failed (the other side's no, a reveal or reply that doesn't check, the time), the
        // other side is told and the mailbox goes: it doesn't wait out `WAIT_MS`. Twice is harmless.
        let out = self.advance(svc);
        if out.is_err() { self.refuse(svc) }
        out
    }

    fn advance(&mut self, svc: &dyn KeyService) -> Result<Asked> {
        loop {
            let got = match &self.stage {
                Stage::Digits(_) if now_ms().saturating_sub(self.start) > WAIT_MS => return fail("the pairing ran out of time"),
                Stage::Digits(ch) => return Ok(Asked::Digits(ch.digits())),
                Stage::Over => return fail("this pairing is over"),
                Stage::Key(_) => self.ib.take(svc, "key")?,
                Stage::Reply(_) => self.ib.take(svc, "reply")?,
                Stage::Welcome(_) => self.ib.take(svc, "welcome")?,
            };
            let Some(data) = got else {
                if now_ms().saturating_sub(self.start) > WAIT_MS { return fail("the pairing ran out of time") }
                return Ok(Asked::Waiting)
            };
            self.stage = match std::mem::replace(&mut self.stage, Stage::Over) {
                Stage::Key(req) => {
                    let (mine, base) = req.reveal(&data)?;
                    self.ib.post(svc, "reveal", &mine)?;
                    let (kem, nc) = base.newcomer();
                    self.ib.post(svc, "kem", &kem)?;
                    Stage::Reply(nc)
                }
                Stage::Reply(nc) => Stage::Digits(nc.finish(&data)?),
                Stage::Welcome(ch) => {
                    let w = super::pair::Welcome::decode(&ch.open(&data)?)?;
                    let _ = svc.pair_close(&self.ib.id);
                    return welcomed(svc, self.device.take().expect("kept until welcomed"), w).map(Asked::Done)
                }
                Stage::Digits(_) | Stage::Over => unreachable!(),
            };
        }
    }

    /// The person's answer to the digits: on yes this device's keys go to the other, which then sends the account's.
    pub fn confirm(&mut self, svc: &dyn KeyService, yes: bool) -> Result<()> {
        if !matches!(self.stage, Stage::Digits(_)) { return fail("no digits to answer") }
        if !yes { self.refuse(svc); return fail("the digits didn't match: nothing was shared") }
        let Stage::Digits(ch) = std::mem::replace(&mut self.stage, Stage::Over) else { unreachable!() };
        let device = self.device.as_ref().expect("kept until welcomed");
        let j = Joining { id: device.id.clone(), sign: device.sign_hex(), xwing: b64::enc(&device.public().to_bytes()), name: self.name.clone() };
        if let Err(e) = self.ib.post(svc, "device", &ch.seal(&serde_json::to_vec(&j).expect("encodes"))) { let _ = svc.pair_close(&self.ib.id); return Err(e) }
        self.stage = Stage::Welcome(ch);
        Ok(())
    }
}

#[cfg(not(target_family = "wasm"))]
/// On the new device (signed in to the same account): answers the code, and once the digits
/// match, gets the keys. `device` is this device's own keys, made for it.
pub fn join(svc: &dyn KeyService, device: DeviceKeys, name: &str, how: Join, ui: &dyn PairUi) -> Result<Unlocked> {
    use super::pair::{Scan, Typed, normalise_code};
    let device = unused_on_log(svc, device)?;
    let (id, base, mut mb);
    match how {
        Join::Qr(uri) => {
            let scan = Scan::parse(&uri)?;
            id = scan.pairing.clone();
            mb = Mailbox::new(svc, &id, "n:");
            let (hello, b) = scan.hello();
            mb.post("hello", &hello)?;
            base = b;
        }
        Join::Code(code) => {
            let asking = pending(svc)?;
            id = svc.pair_list()?.into_iter().find(|p| !asking.contains(p)).ok_or_else(|| Error("no pairing is open: show a code on the other device first".into()))?;
            mb = Mailbox::new(svc, &id, "n:");
            let (t, msg) = Typed::start(&id, &normalise_code(&code));
            mb.post("spake", &msg)?;
            let theirs = mb.wait("spake", ui)?;
            base = t.finish(&theirs)?;
        }
    }
    welcome_out(svc, device, name, &mut mb, base, ui)
}

#[cfg(not(target_family = "wasm"))]
/// The newcomer's side once both have the base key: the ML-KEM step, the digits, the keys taken and checked.
fn welcome_out(svc: &dyn KeyService, device: DeviceKeys, name: &str, mb: &mut Mailbox, base: super::pair::Base, ui: &dyn PairUi) -> Result<Unlocked> {
    let id = mb.ib.id.clone();
    let (kem, nc) = base.newcomer();
    mb.post("kem", &kem)?;
    let ch = nc.finish(&mb.wait("reply", ui)?)?;
    if !ui.confirm(&ch.digits()) { mb.refuse(); return fail("the digits didn't match: nothing was shared") }
    let j = Joining { id: device.id.clone(), sign: device.sign_hex(), xwing: b64::enc(&device.public().to_bytes()), name: name.into() };
    mb.post("device", &ch.seal(&serde_json::to_vec(&j).expect("encodes")))?;
    let w = super::pair::Welcome::decode(&ch.open(&mb.wait("welcome", ui)?)?)?;
    let _ = svc.pair_close(&id);
    welcomed(svc, device, w)
}

/// The newcomer with the holder's welcome: the log checked from the genesis signer up to the entry
/// that added it (not the service's word), and every root key against the log.
fn welcomed(svc: &dyn KeyService, device: DeviceKeys, w: super::pair::Welcome) -> Result<Unlocked> {
    // The log as the holder saw it, up to the entry that added this device: not the service's word.
    let records = records_of(svc)?;
    let members = verify(&records, Some(&w.genesis_signer), Some(&(w.log_seq, w.log_hash.clone())))?;
    if !members.devices.get(&device.id).is_some_and(|d| d.sign == device.sign_hex() && d.revoked.is_none()) { return fail("the other device didn't add this one") }
    let mut arks = BTreeMap::new();
    for (e, _) in &w.arks {
        let k = w.ark(*e)?;
        members.check_ark(*e, &k)?;
        arks.insert(*e, k);
    }
    if !arks.contains_key(&members.epoch) { return fail("the other device didn't share the newest key") }
    Ok(Unlocked { device, members, records, arks })
}
