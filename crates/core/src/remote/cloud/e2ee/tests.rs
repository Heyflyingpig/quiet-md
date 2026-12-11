use super::keys::*;
use super::log::*;
use super::pair::*;
use super::recovery::*;
use super::*;
use crate::remote::cloud::Kind;
use ed25519_dalek::SigningKey;

fn lib() -> LibraryKey { LibraryKey::derive(&[7; 32], "l_test", 1) }

#[test]
fn an_object_opens_only_as_itself() {
    let k = lib();
    let refs = vec!["ab".repeat(20), "cd".repeat(20)];
    let (id, env) = k.seal_object(Kind::Tree, b"a tree", &refs);
    assert_eq!(id.len(), 40);
    assert_eq!(id, k.object_id(Kind::Tree, b"a tree"), "ids are deterministic: dedupe");
    let o = k.open_object(&id, &env).unwrap();
    assert_eq!((o.kind, o.refs.clone(), o.plain.as_slice()), (Kind::Tree, refs.clone(), &b"a tree"[..]));
    // The readable part is what the service sees: kind, epoch and refs.
    let h = Header::parse(&env).unwrap();
    assert_eq!((h.kind, h.epoch, h.refs), (Kind::Tree, 1, refs));
    // Any byte changed, anywhere.
    for i in 0..env.len() {
        let mut bad = env.clone();
        bad[i] ^= 1;
        assert!(k.open_object(&id, &bad).is_err(), "byte {i}");
    }
    // Filed under another id, library, epoch; opened with another key.
    let (other, _) = k.seal_object(Kind::Tree, b"another", &[]);
    assert!(k.open_object(&other, &env).is_err());
    assert!(LibraryKey::derive(&[7; 32], "l_other", 1).open_object(&id, &env).is_err());
    assert!(LibraryKey::derive(&[7; 32], "l_test", 2).open_object(&id, &env).is_err());
    assert!(LibraryKey::derive(&[8; 32], "l_test", 1).open_object(&id, &env).is_err());
    // The same bytes as another kind is another id.
    assert_ne!(k.object_id(Kind::Blob, b"a tree"), id);
}

#[test]
fn ids_need_the_key() {
    // Without the key no one can tell which id a known file would have (confirmation of a file).
    let a = LibraryKey::derive(&[1; 32], "l", 1).object_id(Kind::Blob, b"known");
    let b = LibraryKey::derive(&[2; 32], "l", 1).object_id(Kind::Blob, b"known");
    assert_ne!(a, b);
    assert_ne!(a, crate::remote::cloud::object::object_sha(Kind::Blob, b"known"));
}

#[test]
fn padding_hides_the_exact_size() {
    for n in [0usize, 1, 2, 3, 100, 1000, 4095, 4096, 1 << 20, (1 << 20) + 1, 10_000_000] {
        let p = padme(n);
        assert!(p >= n && (p - n) as f64 <= n as f64 * 0.12 + 1.0, "{n} → {p}");
        let v = pad(&vec![0xAA; n]);
        assert_eq!(unpad(v).unwrap().len(), n);
    }
    assert_eq!(padme(1000), 1024);
    // Sizes close together come out the same.
    assert_eq!(pad(&[1; 9000]).len(), pad(&[1; 9100]).len());
    // Trailing zeros of the plaintext survive.
    assert_eq!(unpad(pad(&[0, 0, 0])).unwrap().as_slice(), &[0, 0, 0]);
}

#[test]
fn meta_and_rows_are_bound_to_their_place() {
    let k = lib();
    let m = k.seal_meta(b"{\"name\":\"Notes\"}");
    assert_eq!(k.open_meta(&m).unwrap().as_slice(), b"{\"name\":\"Notes\"}");
    assert!(LibraryKey::derive(&[7; 32], "l_x", 1).open_meta(&m).is_err());
    let tag = k.path_tag("a/b.md");
    assert_eq!(tag, k.path_tag("a/b.md"));
    assert_ne!(tag, k.path_tag("a/c.md"));
    assert_ne!(tag, LibraryKey::derive(&[7; 32], "l_test", 2).path_tag("a/b.md"), "a new epoch, new tags");
    let r = k.seal_row(&tag, "c1", b"row");
    assert_eq!(k.open_row(&tag, "c1", &r).unwrap().as_slice(), b"row");
    assert!(k.open_row(&tag, "c2", &r).is_err());
    assert!(k.open_row(&k.path_tag("x"), "c1", &r).is_err());
}

#[test]
fn library_keys_wrap_under_the_root_key() {
    let ark = secret();
    let k = new_library_key();
    let w = wrap_library_key(&ark, "l1", 3, &k);
    assert_eq!(*unwrap_library_key(&ark, "l1", 3, &w).unwrap(), *k);
    assert!(unwrap_library_key(&ark, "l2", 3, &w).is_err());
    assert!(unwrap_library_key(&ark, "l1", 4, &w).is_err());
    assert!(unwrap_library_key(&secret(), "l1", 3, &w).is_err());
}

#[test]
fn x_wing_boxes() {
    let me = xwing::PrivateKey::generate();
    let pk = me.public();
    assert_eq!(pk.to_bytes().len(), xwing::PK_BYTES);
    assert!(xwing::Public::from_bytes(&pk.to_bytes()).unwrap() == pk);
    let (ct, ss) = pk.encapsulate();
    assert_eq!(ct.len(), xwing::CT_BYTES);
    assert_eq!(*me.decapsulate(&ct).unwrap(), *ss);
    // The same seed, the same key: what the recovery key and the password rely on.
    assert!(xwing::PrivateKey::from_seed(me.seed()).public() == pk);
    let b = xwing::seal_to(&pk, "root 1", b"the root key");
    assert_eq!(xwing::open_box(&me, "root 1", &b).unwrap().as_slice(), b"the root key");
    assert!(xwing::open_box(&me, "root 2", &b).is_err(), "bound to what it's for");
    assert!(xwing::open_box(&xwing::PrivateKey::generate(), "root 1", &b).is_err());
    let mut bad = b.clone();
    bad[5] ^= 1;
    assert!(xwing::open_box(&me, "root 1", &bad).is_err());
}

#[test]
fn recovery_code_round_trips_typed_loosely() {
    let r = RecoveryKey::generate();
    let code = r.code().unwrap();
    // 7 groups of four, Crockford's alphabet: no I, L, O, U.
    assert_eq!(code.len(), 34);
    assert!(code.split('-').all(|g| g.len() == 4) && code.split('-').count() == 7, "{code}");
    assert!(code.chars().all(|c| c == '-' || c.is_ascii_digit() || (c.is_ascii_uppercase() && !"ILOU".contains(c))), "{code}");
    let same = |t: &str| RecoveryKey::parse(t).map(|k| k.bytes() == r.bytes()).unwrap_or(false);
    assert!(same(&code));
    assert!(same(&code.to_lowercase()), "any case");
    assert!(same(&code.replace('-', "")), "no dashes");
    assert!(same(&format!("  {}  ", code.replace('-', " "))), "spaces");
    assert!(same(&code.replace('0', "O").replace('1', "l")), "O for 0, l for 1");
    assert!(same(&code.replace('1', "I")), "I for 1");
    assert_eq!(RecoveryKey::parse(&code).unwrap().code().unwrap(), code, "read back, shown the same");
    // A key made from a code stands for its HKDF, not the 16 bytes themselves; the escrow key has no code.
    assert!(RecoveryKey::random().code().is_none());
    assert!(RecoveryKey::from_bytes(*r.bytes()).code().is_none());
    // Mistakes say what: a character dropped, one not in the code, one changed or two swapped (the
    // 12-bit check: one in 4096 slips past, and makes another key the account's log doesn't name).
    let flat = code.replace('-', "");
    assert_eq!(RecoveryKey::parse(&flat[1..]).err().unwrap().0, "27 characters, not 28");
    assert_eq!(RecoveryKey::parse(&format!("U{}", &flat[1..])).err().unwrap().0, "character 1 isn't in the code");
    let mut misses = 0;
    for i in 0..40u8 {
        let k = RecoveryKey::from_code_bytes_for_test([i; 16]);
        let f = k.code().unwrap().replace('-', "");
        let mut changed: Vec<char> = f.chars().collect();
        changed[3] = if changed[3] == 'A' { 'B' } else { 'A' };
        let changed: String = changed.into_iter().collect();
        let mut swapped: Vec<char> = f.chars().collect();
        swapped.swap(5, 6);
        let swapped: String = swapped.into_iter().collect();
        for t in [changed, swapped] {
            if t == f { continue }
            match RecoveryKey::parse(&t) { Err(e) => assert_eq!(e.0, "a character is wrong: the check doesn't add up"), Ok(o) => { misses += 1; assert!(o.bytes() != k.bytes()) } }
        }
    }
    assert!(misses <= 1, "{misses}");
}

#[test]
fn recovery_words_round_trip_in_either_list() {
    // An older code: 24 words of 256 random bits, still read.
    let r = RecoveryKey::random();
    let en = r.words(false);
    assert_eq!(en.len(), 24);
    let back = RecoveryKey::parse(&en.join(" ").to_uppercase()).unwrap();
    assert!(back.recipient().public() == r.recipient().public());
    assert_eq!(back.signer().verifying_key(), r.signer().verifying_key());
    let zh = r.words(true);
    assert!(RecoveryKey::parse(&zh.concat()).unwrap().recipient().public() == r.recipient().public(), "Chinese typed without spaces");
    assert!(RecoveryKey::parse(&format!("  {}  ", en.join(",  "))).is_ok());
    // A word off the list says which. Two words swapped: the check (8 bits, in the last word) fails, or
    // (about 1 in 256) they make another key, which the account's device log doesn't name, so a
    // recovery with it is refused (account::recover); never the account's key from the wrong words.
    let mut typo = en.clone();
    typo[4] = "notaword".into();
    assert_eq!(RecoveryKey::parse(&typo.join(" ")).err().unwrap().0, "word 5 isn't on the list");
    // On fixed keys: the check is 8 bits, so a random key's swap passes it one time in 256 (it did on CI).
    for i in 1..=16u8 {
        let w = RecoveryKey::from_bytes([i; 32]).words(false);
        let mut swapped = w.clone();
        swapped.swap(0, 1);
        if swapped != w { assert!(RecoveryKey::parse(&swapped.join(" ")).is_err(), "key {i}") }
    }
    // A random key: a swap that passes the check makes another key (the account refuses it).
    let mut swapped = en.clone();
    swapped.swap(0, 1);
    if swapped != en && let Ok(k) = RecoveryKey::parse(&swapped.join(" ")) { assert!(k.bytes() != r.bytes()) }
    assert!(RecoveryKey::parse(&en[..23].join(" ")).is_err());
}

#[test]
fn a_password_stands_for_a_key() {
    // Light parameters for the test; the real ones are PasswordParams::new().
    let p = PasswordParams { m: 19 * 1024, t: 2, p: 1, salt: vec![9; 16] };
    let a = password_recipient("correct horse battery", &p).unwrap();
    assert!(password_recipient("correct horse battery", &p).unwrap().public() == a.public());
    assert!(password_recipient("correct horse batterz", &p).unwrap().public() != a.public());
    assert!(password_recipient("short", &p).is_err());
    assert!(password_recipient("correct horse battery", &PasswordParams { m: 1024, ..p.clone() }).is_err());
    assert_eq!(PasswordParams::new().m, 128 * 1024);
}

fn body(seq: u64, prev: &str, signer: &SigningKey, action: Action) -> Body {
    Body { seq, prev: prev.into(), signer: hex(signer.verifying_key().as_bytes()), time: 0, action }
}

fn device(id: &str) -> (SigningKey, Action) {
    let s = SigningKey::from_bytes(&random());
    let x = xwing::PrivateKey::generate();
    let a = Action::AddDevice { device: id.into(), sign: hex(s.verifying_key().as_bytes()), xwing: b64::enc(&x.public().to_bytes()), name: String::new() };
    (s, a)
}

#[test]
fn the_device_log_checks_every_link_and_signature() {
    let r = RecoveryKey::generate();
    let rs = r.signer();
    let rsign = hex(rs.verifying_key().as_bytes());
    let recovery = Recipient { kind: "recovery".into(), sign: rsign.clone(), xwing: b64::enc(&r.recipient().public().to_bytes()), params: None };
    let mut log = vec![Record::sign(&body(0, "", &rs, Action::Genesis { recovery, check: "c".into() }), &rs)];
    let (a, add_a) = device("a");
    log.push(Record::sign(&body(1, &log[0].hash(), &rs, add_a), &rs));
    let (b, add_b) = device("b");
    log.push(Record::sign(&body(2, &log[1].hash(), &a, add_b), &a));
    let m = verify(&log, Some(&rsign), None).unwrap();
    assert_eq!(m.devices.len(), 2);
    assert_eq!(m.recipients().len(), 3);
    let seen = m.last.clone();
    // a revokes b; b can sign no more.
    log.push(Record::sign(&body(3, &log[2].hash(), &a, Action::Revoke { device: "b".into() }), &a));
    log.push(Record::sign(&body(4, &log[3].hash(), &a, Action::Rotate { epoch: 2, check: "h".into() }), &a));
    let m = verify(&log, Some(&rsign), Some(&seen)).unwrap();
    assert_eq!(m.epoch, 2);
    assert_eq!(m.recipients().len(), 2);
    assert!(m.signer_at(&hex(b.verifying_key().as_bytes()), 2).is_some());
    assert!(m.signer_at(&hex(b.verifying_key().as_bytes()), 3).is_none());
    let mut by_b = log.clone();
    by_b.push(Record::sign(&body(5, &log[4].hash(), &b, Action::Rotate { epoch: 3, check: "h".into() }), &b));
    assert!(verify(&by_b, None, None).is_err(), "a revoked device signs nothing");
    // Rolled back, forked, broken link, forged signature, another recovery key, skipped epoch.
    assert!(verify(&log[..2], None, Some(&seen)).is_err());
    let mut fork = log[..2].to_vec();
    let (_, add_c) = device("c");
    fork.push(Record::sign(&body(2, &log[1].hash(), &rs, add_c), &rs));
    assert!(verify(&fork, None, Some(&seen)).is_err());
    let mut broken = log.clone();
    broken.remove(2);
    assert!(verify(&broken, None, None).is_err());
    let mut forged = log.clone();
    forged[3] = Record { body: forged[3].body.replace("\"b\"", "\"a\""), sig: forged[3].sig.clone(), cosig: None };
    assert!(verify(&forged, None, None).is_err());
    assert!(verify(&log, Some(&hex(SigningKey::from_bytes(&random()).verifying_key().as_bytes())), None).is_err());
    let mut skip = log[..4].to_vec();
    skip.push(Record::sign(&body(4, &log[3].hash(), &a, Action::Rotate { epoch: 3, check: "h".into() }), &a));
    assert!(verify(&skip, None, None).is_err());
    // An outsider's key signs nothing.
    let mut outsider = log.clone();
    let x = SigningKey::from_bytes(&random());
    outsider.push(Record::sign(&body(5, &log[4].hash(), &x, Action::Revoke { device: "a".into() }), &x));
    assert!(verify(&outsider, None, None).is_err());
}

/// A key held off the devices comes onto the log only with its own signature on the entry (cloud-
/// sec-review 2026-12-10, finding 2): the service forging a log that starts with a recovery key of
/// its own and then names the real one gets nowhere, and the escrow key signs nothing but its own
/// device's AddDevice.
#[test]
fn a_held_key_comes_onto_the_log_only_by_its_own_signature() {
    let held = |k: &RecoveryKey, kind: &str| Recipient { kind: kind.into(), sign: hex(k.signer().verifying_key().as_bytes()), xwing: b64::enc(&k.recipient().public().to_bytes()), params: None };
    let real = RecoveryKey::generate();
    // The service's own log: its genesis, then the real key named, signed only by the service's key.
    let mine = RecoveryKey::generate();
    let ms = mine.signer();
    let mut forged = vec![Record::sign(&body(0, "", &ms, Action::Genesis { recovery: held(&mine, "recovery"), check: "c".into() }), &ms)];
    forged.push(Record::sign(&body(1, &forged[0].hash(), &ms, Action::Recipient { recipient: held(&real, "recovery") }), &ms));
    assert!(verify(&forged, None, None).is_err(), "the real key never signed it");
    // Its signature lifted from another log doesn't fit: it covers that log's entry (its seq, its prev).
    let elsewhere = Record::sign(&body(1, "other", &ms, Action::Recipient { recipient: held(&real, "recovery") }), &ms).cosign(&real.signer());
    forged[1].cosig = elsewhere.cosig.clone();
    assert!(verify(&forged, None, None).is_err());
    // The honest way: the key brought in signs for itself.
    forged[1] = Record::sign(&body(1, &forged[0].hash(), &ms, Action::Recipient { recipient: held(&real, "recovery") }), &ms).cosign(&real.signer());
    let m = verify(&forged, None, None).unwrap();
    assert_eq!(m.recovery.unwrap().sign, held(&real, "recovery").sign);

    // The escrow key: on the log with its signature, may add a device, nothing else.
    let rk = RecoveryKey::generate();
    let rs = rk.signer();
    let mut log = vec![Record::sign(&body(0, "", &rs, Action::Genesis { recovery: held(&rk, "recovery"), check: "c".into() }), &rs)];
    let (a, add_a) = device("a");
    log.push(Record::sign(&body(1, &log[0].hash(), &rs, add_a), &rs));
    let esc = RecoveryKey::generate();
    log.push(Record::sign(&body(2, &log[1].hash(), &a, Action::Recipient { recipient: held(&esc, "escrow") }), &a).cosign(&esc.signer()));
    let (_, add_b) = device("b");
    let mut ok = log.clone();
    ok.push(Record::sign(&body(3, &log[2].hash(), &esc.signer(), add_b), &esc.signer()));
    let m = verify(&ok, None, None).unwrap();
    assert_eq!(m.devices["b"].via, "escrow");
    assert_eq!(m.recipients().len(), 3, "a, b, the recovery key: the escrow key is spent");
    let (_, add_d) = device("d");
    let mut twice = ok.clone();
    twice.push(Record::sign(&body(4, &ok[3].hash(), &esc.signer(), add_d), &esc.signer()));
    assert!(verify(&twice, None, None).is_err(), "an escrow key lets in one device only");
    assert_eq!(m.devices["a"].via, "device", "the first device, right after the genesis");
    for action in [Action::Revoke { device: "a".into() }, Action::Rotate { epoch: 2, check: "h".into() }, Action::Recipient { recipient: held(&RecoveryKey::generate(), "recovery") }] {
        let mut bad = log.clone();
        bad.push(Record::sign(&body(3, &log[2].hash(), &esc.signer(), action), &esc.signer()).cosign(&esc.signer()));
        assert!(verify(&bad, None, None).is_err(), "the escrow key may only add a device");
    }
    // Turned off (no second signature needed): it signs nothing more and gets no new epoch.
    let mut off = log.clone();
    off.push(Record::sign(&body(3, &log[2].hash(), &a, Action::Recipient { recipient: Recipient { kind: "escrow".into(), sign: String::new(), xwing: String::new(), params: None } }), &a));
    assert_eq!(verify(&off, None, None).unwrap().recipients().len(), 2);
    let (_, add_c) = device("c");
    off.push(Record::sign(&body(4, &off[3].hash(), &esc.signer(), add_c), &esc.signer()));
    assert!(verify(&off, None, None).is_err());
}

fn finish_pairing(holder_base: Base, newcomer_base: Base) -> (Channel, Channel) {
    let (msg, newcomer) = newcomer_base.newcomer();
    let (hc, reply) = holder_base.holder(&msg).unwrap();
    (hc, newcomer.finish(&reply).unwrap())
}

#[test]
fn pairing_by_qr_code() {
    let show = Show::new("p_1");
    let scan = Scan::parse(&show.uri()).unwrap();
    assert_eq!(scan.pairing, "p_1");
    let (hello, scanner) = scan.hello();
    let shower = show.accept(&hello).unwrap();
    // Either side may hold the keys: here the scanner (a phone) sends them to the screen.
    let (holder, newcomer) = finish_pairing(scanner, shower);
    assert_eq!(holder.digits(), newcomer.digits());
    let sealed = holder.seal(b"the root key");
    assert_eq!(newcomer.open(&sealed).unwrap().as_slice(), b"the root key");
}

#[test]
fn the_service_in_the_middle_of_a_qr_pairing_gets_nothing() {
    let show = Show::new("p_1");
    // The service never sees the code, only the mailbox: it answers with a key of its own.
    let fake = Show::new("p_1");
    let (hello, _) = Scan::parse(&fake.uri()).unwrap().hello();
    assert!(show.accept(&hello).is_err(), "it doesn't know the code's secret");
    // Swapping the scanner's key in an honest hello breaks its confirmation.
    let show = Show::new("p_2");
    let (mut hello, _) = Scan::parse(&show.uri()).unwrap().hello();
    hello[..32].copy_from_slice(&random::<32>());
    assert!(show.accept(&hello).is_err());
}

#[test]
fn pairing_by_typed_code() {
    let code = new_code(7);
    assert_eq!(code.split('-').count(), 4);
    let (a, ma) = Typed::start("p_9", &code);
    let (b, mb) = Typed::start("p_9", &format!("  {} ", code.to_uppercase().replace('-', " ")));
    let (ka, kb) = (a.finish(&mb).unwrap(), b.finish(&ma).unwrap());
    let (holder, newcomer) = finish_pairing(ka, kb);
    assert_eq!(holder.digits(), newcomer.digits());
    assert_eq!(newcomer.open(&holder.seal(b"k")).unwrap().as_slice(), b"k");
    // A wrong code (or the service guessing): the newcomer's key fails the holder's check.
    let (a, ma) = Typed::start("p_9", &code);
    let (b, mb) = Typed::start("p_9", "7-wrong-guess-here");
    let (ka, kb) = (a.finish(&mb).unwrap(), b.finish(&ma).unwrap());
    let (msg, _) = kb.newcomer();
    assert!(ka.holder(&msg).is_err());
}

/// The service in the middle of a 允许 pairing (cloud-sec-review 2026-12-10, finding 1): it plays the
/// newcomer to the holder H (so it learns H's digits) and the holder to the real newcomer N, and
/// then re-encapsulates to N's ML-KEM key looking for a channel that shows N the same digits. The
/// digits are the base key's, fixed once N reveals the key it committed to: grinding the ML-KEM
/// step moves nothing, and the base keys are out of its hands (it commits before it sees H's key,
/// and gives N its key before N reveals).
#[test]
fn the_service_in_the_middle_of_an_allow_pairing_cant_grind_the_digits() {
    // The honest pairing first: both see the same digits.
    let (req, commit) = Request::new("p_a");
    let (ans, hkey) = Answer::new("p_a", &commit).unwrap();
    let (revealed, nb) = req.reveal(&hkey).unwrap();
    let hb = ans.finish(&revealed).unwrap();
    assert_eq!(hb.digits(), nb.digits());
    let (h, n) = finish_pairing(hb, nb);
    assert_eq!(h.digits(), n.digits());

    // To H the service is a newcomer: H's digits come out of a base key it can't steer.
    let (sreq, scommit) = Request::new("p_h");
    let (hans, hkey) = Answer::new("p_h", &scommit).unwrap();
    let (srev, _) = sreq.reveal(&hkey).unwrap();
    let shown_on_h = hans.finish(&srev).unwrap().digits();
    // To N it is the holder: once N has revealed, N's digits are fixed whatever comes back.
    let (nreq, ncommit) = Request::new("p_n");
    let (sans, skey) = Answer::new("p_n", &ncommit).unwrap();
    let (nrev, nbase) = nreq.reveal(&skey).unwrap();
    let sbase = sans.finish(&nrev).unwrap();
    let on_n = nbase.digits();
    let (kem, _newcomer) = nbase.newcomer();
    let mut sbase = Some(sbase);
    let mut tried = std::collections::BTreeSet::new();
    for _ in 0..3000 {
        // The holder half consumes the base key; rebuild the same one each time from a clone of its parts.
        let b = sbase.take().unwrap();
        let again = b.clone_for_test();
        let (ch, _) = b.holder(&kem).unwrap();
        tried.insert(ch.digits());
        sbase = Some(again);
    }
    assert_eq!(tried.len(), 1, "re-encapsulating changed the digits");
    assert_eq!(tried.into_iter().next().unwrap(), on_n);
    // The two are equal only by chance, one in ten thousand.
    let _ = shown_on_h;
    // A key that isn't the committed one is refused outright.
    let (req, commit) = Request::new("p_c");
    let (ans, hkey) = Answer::new("p_c", &commit).unwrap();
    let _ = req.reveal(&hkey).unwrap();
    let (other, _) = Request::new("p_c").0.reveal(&hkey).unwrap();
    assert!(ans.finish(&other).is_err());
}

/// The draft's own vectors (draft-connolly-cfrg-xwing-kem, spec/test-vectors.json, as RustCrypto's x-wing ships them).
#[test]
fn x_wing_matches_the_draft() {
    let v: Vec<serde_json::Value> = serde_json::from_str(include_str!("xwing-vectors.json")).unwrap();
    for t in v {
        let h = |k: &str| unhex(t[k].as_str().unwrap()).unwrap();
        let k = xwing::PrivateKey::from_seed(&h("sk").try_into().unwrap());
        assert_eq!(k.public().to_bytes(), h("pk"));
        let e = h("eseed");
        let (ct, ss) = k.public().encapsulate_from(&e[..32].try_into().unwrap(), &e[32..].try_into().unwrap());
        assert_eq!(ct, h("ct"));
        assert_eq!(ss.to_vec(), h("ss"));
        assert_eq!(k.decapsulate(&ct).unwrap().to_vec(), h("ss"));
    }
}
