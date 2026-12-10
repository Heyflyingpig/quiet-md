//! End-to-end encryption on the desktop (docs/design/cloud-e2ee.md §6, §15; the user, 2026-12-10: 足够安全，又不
//! 给用户增加心智负担): what [`super::Cloud`]'s status says of it and the pairings behind 允许. The keys are set up,
//! brought back and migrated to by the runtime with nothing asked (`local::Home::ensure_keys`); what is left for
//! the person: a new device asking to be let in (允许, after both screens show the same four digits), this one
//! asking (it does so by itself, and waits), a QR code for a phone, the devices that can open the files (移除),
//! and the recovery words, optional.

use super::runtime::{Event, background, log};
use fdl_core::remote::cloud::api::Library;
use fdl_core::remote::cloud::e2ee::account::{self as acc, DeviceKeys, Hold, Join, PairUi, Unlocked};
use fdl_core::remote::cloud::local::{self, Api, Device, Home, Keys};
use fdl_core::remote::cloud::status::{E2ee, E2eeDevice, E2eeJoin, Pairing};
use fdl_core::remote::Http;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long 允许's digits wait for the person before the pairing stops (nothing shared).
const CONFIRM_WAIT: Duration = Duration::from_secs(180);
/// New devices asking, looked for this often while signed in with the keys.
pub const JOINS_EVERY: Duration = Duration::from_secs(30);
/// The one reminder to 导出恢复码 was exported or waved away (a file in the app's data, per service).
fn reminded_file(home: &Home) -> std::path::PathBuf { home.data.join("cloud").join(format!("e2ee-reminded-{}", fdl_core::remote::cloud::local::host(&home.base))) }

/// What a look at the account found (off the main thread, with the account's own).
#[derive(Clone, Debug, Default)]
pub struct Look { pub on: bool, pub waiting: bool, pub devices: Vec<E2eeDevice>, pub recovery: bool, pub escrowed: bool, pub reminded: bool, pub joins: Vec<E2eeJoin>, pub password: bool }

/// A request not made: this device has the keys already.
const HAVE_KEYS: &str = "this device has the keys already";

/// What the threads tell the runtime.
#[derive(Debug)]
pub enum News {
    Look(Look),
    Joins(Vec<E2eeJoin>),
    /// Pairing number `.0` got this far.
    Pairing(u64, Pairing),
    /// Pairing number `.0` ended: the device let in (its name; empty for this one), or why not.
    Ended(u64, Result<String, String>),
}

/// Sets the keys up or brings them back as needed, then what 设置 › 同步 shows; None when the service
/// couldn't be asked (what was known stays).
pub fn look(home: &Home, api: &Api) -> Option<Look> {
    let d = home.device().ok()?;
    let reminded = reminded_file(home).exists();
    match home.ensure_keys(api, &d) {
        Ok(Keys::Off) => Some(Look::default()),
        Ok(Keys::NeedsDevice) => Some(Look { on: true, waiting: true, reminded, ..Default::default() }),
        Ok(Keys::Ready) => {
            let (devices, password) = home.unlocked(api).ok().flatten().map(|u| { let u = u.lock().unwrap_or_else(|e| e.into_inner()); (devices(&u), u.has_password()) }).unwrap_or_default();
            Some(Look { on: true, waiting: false, devices, recovery: true, escrowed: home.escrowed(), reminded, joins: joins(home, api), password })
        }
        Err(e) => { log(&format!("cloud: end-to-end keys: {e}")); None }
    }
}

/// The devices that can open the files, this one first.
/// New devices asking, with when the service opened each request.
pub fn joins(home: &Home, api: &Api) -> Vec<E2eeJoin> { home.join_requests_at(api).into_iter().map(|(id, since)| E2eeJoin { id, since }).collect() }

fn devices(u: &Unlocked) -> Vec<E2eeDevice> {
    let mut out: Vec<E2eeDevice> = u.members.devices.iter().filter(|(_, d)| d.revoked.is_none())
        .map(|(id, d)| E2eeDevice { id: id.clone(), name: u.device_name(id).unwrap_or_default(), here: *id == u.device.id, via: if d.via == "device" { String::new() } else { d.via.to_string() }, since: d.time }).collect();
    out.sort_by_key(|d| !d.here);
    out
}

/// The account's keys as this device holds them, read afresh: a pairing can wait minutes for the person, and
/// the copy the folders' syncs share stays free meanwhile (it is replaced by this one once the pairing is done).
fn fresh(home: &Home, api: &Api) -> Result<Unlocked, String> {
    let dk = home.device_keys().ok_or_else(|| "this device doesn't have the keys".to_string())?;
    let t = home.trusted().ok_or_else(|| "this device lost track of the device list".to_string())?;
    acc::unlock(api, dk, &t).map_err(|e| e.0)
}

/// What a pairing that stopped says to the person (the core's reasons are for logs).
/// Two or more devices asking at once: none is let in (one may be forged), the new device asks again.
pub fn several_text() -> String { crate::settings::tr("有多个设备同时请求加入，为了安全没有允许。请在新设备上取消，再重新发起。", "Several devices are asking to join at once, so none was let in, to be safe. Cancel on the new device and ask again.").into() }

fn stopped_text(e: &str) -> String {
    use crate::settings::tr;
    if e.starts_with("password: ") { tr("恢复密码不对，请再输一次。", "That recovery password isn’t right. Try again.").into() }
    else if e == "several asking" { several_text() }
    else if e.starts_with("recovery: ") { tr("恢复码不对，请对照着再输一次。", "That recovery code isn’t right. Check it and try again.").into() }
    else if e.contains("didn't match") && e.contains("digits") { tr("数字不一样，已经取消，没有共享任何内容。", "The digits didn’t match, so it stopped. Nothing was shared.").into() }
    else if e.contains("stopped the pairing") { tr("另一台设备没有允许。", "The other device didn’t allow it.").into() }
    else if e.contains("not asking") { tr("这个二维码已经失效，请在另一台设备上重新打开。", "This code is no longer valid. Open it again on the other device.").into() }
    else if e.contains("ran out of time") { tr("等了太久，已经取消。", "It waited too long and stopped.").into() }
    else { crate::localized_format!("没有完成：{}", "It didn’t finish: {}", e) }
}

/// What the screens do during a pairing: show its code and digits through the status; 允许's digits wait for
/// the person's answer (the new device's side just shows them: the device letting it in decides).
struct Ui { tx: Sender<Event>, turn: u64, stop: Arc<AtomicBool>, answer: Option<Mutex<Receiver<bool>>>, code: Mutex<Option<String>>, kind: Kind }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Allow, Ask, Show }

impl PairUi for Ui {
    fn show(&self, code: &str) {
        *self.code.lock().unwrap_or_else(|e| e.into_inner()) = Some(code.to_string());
        let _ = self.tx.send(Event::E2ee(News::Pairing(self.turn, Pairing::Showing { code: code.into(), digits: None })));
    }
    fn confirm(&self, digits: &str) -> bool {
        let digits = Some(digits.to_string());
        let p = match self.kind {
            Kind::Allow => Pairing::Allowing { digits },
            Kind::Ask => Pairing::Asking { digits },
            Kind::Show => Pairing::Showing { code: self.code.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default(), digits },
        };
        let _ = self.tx.send(Event::E2ee(News::Pairing(self.turn, p)));
        let Some(rx) = &self.answer else { return true };
        let rx = rx.lock().unwrap_or_else(|e| e.into_inner());
        let start = Instant::now();
        loop {
            match rx.recv_timeout(Duration::from_millis(400)) {
                Ok(yes) => return yes,
                Err(RecvTimeoutError::Timeout) if !self.cancelled() && start.elapsed() < CONFIRM_WAIT => {}
                Err(_) => return false,
            }
        }
    }
    fn cancelled(&self) -> bool { self.stop.load(Ordering::SeqCst) }
    // This device asking by itself looks every 2.5 s while a window of Quiet's is in front; behind, a computer every 10 s
    // (the person may be at the other device tapping 允许), a phone not at all (the system suspends it anyway).
    fn pace(&self) -> Option<Duration> {
        if FRONT.load(Ordering::Relaxed) { Some(Duration::from_millis(2500)) } else if cfg!(mobile) { None } else { Some(Duration::from_secs(10)) }
    }
}

/// Whether a window of Quiet's is in front (app.rs's activation observer): this device's own asking reads its mailbox only then.
pub static FRONT: AtomicBool = AtomicBool::new(true);

/// What starts a pairing. `Join`: this device scanned another's QR code (`quietmd://pair?…`, a phone's camera or the
/// link opened): it joins through it, its digits shown as when asking.
#[derive(Clone, Debug)]
pub enum Start { Allow(String), Ask, Show, Join(String), Recover(String), Password(String) }

/// End-to-end encryption as the runtime keeps it.
#[derive(Default)]
pub struct State {
    look: Look,
    pairing: Option<Pairing>,
    /// The pairing thread's number (an older one's news is dropped), its stop flag, and where 允许's answer goes.
    turn: u64,
    running: Option<(Kind, Arc<AtomicBool>)>,
    answer: Option<Sender<bool>>,
    /// This device's own asking stopped (the other device said no): asked again on 再试一次.
    held: bool,
    /// New devices already told of in a toast.
    told: HashSet<String>,
    /// Requests put aside with 忽略 (not this person's): not offered again (they run out in ten minutes).
    ignored: HashSet<String>,
    pub last_joins: Option<Instant>,
    /// The turn of a 用恢复码找回 (or password) under way, and why the last one didn't work: its dialog waits for it.
    recover: Option<u64>,
    recover_error: Option<String>,
}

/// What the runtime gives a pairing or an action to run with.
pub struct With { pub home: Home, pub http: Arc<dyn Http + Send + Sync>, pub token: String, pub device: Device, pub tx: Sender<Event> }

impl With {
    pub fn api(&self) -> Api { let mut api = self.home.api(self.http.clone(), local::platform()); api.token = Some(self.token.clone()); api }
}

/// What the main thread does after news: a toast, and whether to look at the account again (and sync).
#[derive(Default)]
pub struct After { pub toast: Option<String>, pub refresh: bool, pub sync: bool }

impl State {
    /// 设置 › 同步's part (`libraries`: the account's, for the locks).
    pub fn status(&self, libraries: &[Library], known: &std::collections::BTreeSet<String>) -> E2ee {
        let l = &self.look;
        if !l.on { return E2ee::default() }
        E2ee {
            on: true,
            waiting: l.waiting,
            // the list as last fetched, and what this device has marked since (a folder it just encrypted)
            encrypted: libraries.iter().filter(|x| x.encrypted() || known.contains(&x.id)).map(|x| x.id.clone()).chain(known.iter().filter(|k| !libraries.iter().any(|x| &x.id == *k)).cloned()).collect(),
            devices: l.devices.clone(),
            joins: l.joins.iter().filter(|j| !self.ignored.contains(&j.id)).cloned().collect(),
            pairing: self.pairing.clone(),
            recovery: l.recovery,
            remind: l.recovery && !l.escrowed && !l.reminded && l.devices.len() == 1,
            password: l.password,
            recovering: self.recover.is_some_and(|t| t == self.turn && self.running.as_ref().is_some_and(|(_, stop)| !stop.load(Ordering::SeqCst))),
            recover_error: self.recover_error.clone(),
            ..Default::default()
        }
    }

    pub fn on(&self) -> bool { self.look.on && !self.look.waiting }
    pub fn running(&self) -> bool { self.running.is_some() }

    /// Signed out: nothing kept but who was told of.
    pub fn reset(&mut self) { self.cancel(); *self = State::default() }

    pub fn took(&mut self, n: News, with: Option<With>) -> After {
        let mut after = After::default();
        match n {
            News::Look(l) => {
                let fresh: Vec<String> = l.joins.iter().filter(|j| !self.told.contains(&j.id)).map(|j| j.id.clone()).collect();
                if !fresh.is_empty() && !self.running() {
                    after.toast = Some(crate::settings::tr("有一台新设备请求打开你同步的文件夹，可以在 设置 › 同步 里允许。", "A new device is asking to open your synced folders. You can allow it in Settings › Sync.").into());
                }
                self.told.extend(fresh);
                // keys come some other way meanwhile (another device's escrow, a restart): the asking stops
                if !l.waiting && matches!(self.running, Some((Kind::Ask, _))) { self.cancel() }
                self.look = l;
                // this device asks to be let in by itself, and asks again after a wait ran out
                if self.look.waiting && !self.running() && !self.held && let Some(w) = with { self.start(Start::Ask, w) }
            }
            News::Joins(j) => {
                let fresh: Vec<String> = j.iter().filter(|x| !self.told.contains(&x.id)).map(|x| x.id.clone()).collect();
                if !fresh.is_empty() && !self.running() {
                    after.toast = Some(crate::settings::tr("有一台新设备请求打开你同步的文件夹，可以在 设置 › 同步 里允许。", "A new device is asking to open your synced folders. You can allow it in Settings › Sync.").into());
                }
                self.told.extend(fresh);
                self.look.joins = j;
            }
            News::Pairing(g, p) => if g == self.turn && self.running() { self.pairing = Some(p) },
            News::Ended(g, r) => {
                if g != self.turn { return after }
                if self.recover.take() == Some(g) { self.recover_error = r.as_ref().err().map(|e| stopped_text(e)) }
                let kind = self.running.take().map(|(k, stop)| (k, stop.load(Ordering::SeqCst)));
                self.answer = None;
                match (kind, r) {
                    (None, _) | (Some((_, true)), _) => self.pairing = None,
                    (Some((Kind::Ask, _)), Err(e)) if e == HAVE_KEYS => { self.pairing = None; self.look.waiting = false }
                    (Some((Kind::Ask, _)), Ok(_)) => {
                        self.pairing = None;
                        self.look.waiting = false;
                        after.toast = Some(crate::settings::tr("现在可以打开同步的文件夹了。", "Your synced folders can be opened here now.").into());
                        after.refresh = true;
                        after.sync = true;
                    }
                    (Some(_), Ok(name)) => {
                        self.pairing = None;
                        after.toast = Some(if name.is_empty() { crate::settings::tr("已允许新设备打开同步的文件夹。", "The new device can open your synced folders now.").to_string() }
                            else { crate::localized_format!("已允许「{}」打开同步的文件夹。", "“{}” can open your synced folders now.", name) });
                        after.refresh = true;
                    }
                    // a wait that ran out: asked again quietly at the next look
                    (Some((Kind::Ask, _)), Err(e)) if e.contains("ran out of time") => { self.pairing = None; after.refresh = true }
                    (Some((k, _)), Err(e)) => {
                        log(&format!("cloud: end-to-end pairing: {e}"));
                        // the other device said no: this one waits for 再试一次; a mistyped recovery code or password doesn't stop the asking
                        if k == Kind::Ask && !e.starts_with("recovery: ") && !e.starts_with("password: ") { self.held = true }
                        self.pairing = Some(Pairing::Stopped(stopped_text(&e)));
                    }
                }
            }
        }
        after
    }

    /// Starts a pairing (one at a time; this device's own asking gives way to anything the person starts).
    pub fn start(&mut self, what: Start, w: With) {
        // its thread ends by itself (stopped); what it says then carries an older turn and is dropped
        if matches!(self.running, Some((Kind::Ask, _))) && !matches!(what, Start::Ask) { self.cancel(); self.running = None }
        if self.running() { return }
        let kind = match what { Start::Allow(_) => Kind::Allow, Start::Ask | Start::Join(_) | Start::Recover(_) | Start::Password(_) => Kind::Ask, Start::Show => Kind::Show };
        self.turn += 1;
        let turn = self.turn;
        self.recover = matches!(what, Start::Recover(_) | Start::Password(_)).then_some(turn);
        if self.recover.is_some() { self.recover_error = None }
        let stop = Arc::new(AtomicBool::new(false));
        let (atx, arx) = channel();
        self.answer = (kind != Kind::Ask).then_some(atx);
        self.running = Some((kind, stop.clone()));
        self.held = false;
        self.pairing = Some(match kind { Kind::Allow => Pairing::Allowing { digits: None }, Kind::Ask => Pairing::Asking { digits: None }, Kind::Show => Pairing::Showing { code: String::new(), digits: None } });
        let ui = Ui { tx: w.tx.clone(), turn, stop, answer: (kind != Kind::Ask).then(|| Mutex::new(arx)), code: Mutex::new(None), kind };
        background("cloud-e2ee-pair", move || {
            let api = w.api();
            let r = (|| match what {
                Start::Allow(id) => {
                    // A code scanned off another screen (a browser's `quietmd://allow?p=`) names a pairing: only one
                    // of this account's devices asking is let in, else nothing is done.
                    let asking = acc::pending(&api).map_err(|e| e.0)?;
                    if !asking.contains(&id) { return Err("not asking: the code is no longer valid".to_string()) }
                    // two asking at once: one may be forged by someone holding this account's session (a stolen
                    // login can open a request, not let it in); none is let in until only one asks
                    if asking.len() > 1 { return Err("several asking".to_string()) }
                    let mut u = fresh(&w.home, &api)?;
                    let new = acc::allow(&api, &mut u, &id, &ui).map_err(|e| e.0)?;
                    let name = u.device_name(&new).unwrap_or_default();
                    w.home.keep_unlocked(u);
                    Ok(name)
                }
                Start::Show => {
                    let mut u = fresh(&w.home, &api)?;
                    let new = acc::hold(&api, &mut u, Hold::Qr, &ui).map_err(|e| e.0)?;
                    let name = u.device_name(&new).unwrap_or_default();
                    w.home.keep_unlocked(u);
                    Ok(name)
                }
                // a look taken before this device was let in can still say it waits: no new request then (it
                // would sit among the account's open ones, and 允许 on it would wait on nobody)
                Start::Ask if w.home.device_keys().is_some() => Err(HAVE_KEYS.to_string()),
                // 用恢复码找回: the words typed, the device added under the recovery key
                Start::Recover(text) => {
                    let rk = fdl_core::remote::cloud::e2ee::recovery::RecoveryKey::parse(&text).map_err(|e| format!("recovery: {}", e.0))?;
                    let u = acc::recover(&api, &rk, DeviceKeys::generate(&w.device.id), &w.device.name).map_err(|e| format!("recovery: {}", e.0))?;
                    w.home.keep_unlocked(u);
                    Ok(String::new())
                }
                // 用恢复密码找回 (§6.4): Argon2id, about a second, then the device added under the password
                Start::Password(pw) => {
                    w.home.recover_with_password(&api, &w.device, &pw).map_err(|e| format!("password: {e}"))?;
                    Ok(String::new())
                }
                Start::Ask | Start::Join(_) => {
                    let dk = DeviceKeys::generate(&w.device.id);
                    let u = match what { Start::Join(uri) => acc::join(&api, dk, &w.device.name, Join::Qr(uri), &ui), _ => acc::request(&api, dk, &w.device.name, &ui) }.map_err(|e| e.0)?;
                    w.home.keep_unlocked(u);
                    Ok(String::new())
                }
            })();
            let _ = w.tx.send(Event::E2ee(News::Ended(turn, r)));
        });
    }

    /// The person's answer to the digits shown (允许 or not).
    pub fn answer(&mut self, yes: bool) { if let Some(a) = self.answer.take() { let _ = a.send(yes); } }

    /// Stops the pairing under way (nothing is shared), or puts away how the last one ended.
    pub fn cancel(&mut self) {
        if let Some((_, stop)) = &self.running { stop.store(true, Ordering::SeqCst) }
        self.answer(false);
        self.pairing = None;
    }

    /// Ask to be let in again after the other device said no.
    pub fn retry(&mut self, w: With) { self.held = false; self.pairing = None; self.start(Start::Ask, w) }

    /// 忽略 on a request to join (it wasn't this person's).
    pub fn ignore(&mut self, id: String) { self.ignored.insert(id); }

    /// 导出恢复码's reminder exported or waved away: not shown again.
    pub fn dismiss(&mut self, home: &Home) {
        let f = reminded_file(home);
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(&f, b"");
        self.look.reminded = true;
    }
}

/// Takes `device` off the devices that can open the files (from another device: never this one); every
/// encrypted library of the account gets new keys it never sees. Then the account is looked at again.
pub fn revoke(w: With, device: String) {
    background("cloud-e2ee-revoke", move || {
        let api = w.api();
        let r = fresh(&w.home, &api).and_then(|mut u| { u.revoke(&api, &device).map_err(|e| e.0)?; w.home.keep_unlocked(u); Ok(()) });
        match r {
            Ok(()) => if let Some(l) = look(&w.home, &api) { let _ = w.tx.send(Event::E2ee(News::Look(l))); },
            Err(e) => { log(&format!("cloud: removing a device: {e}")); let _ = w.tx.send(Event::Failed(crate::localized_format!("没能移除这台设备：{}", "Couldn’t remove the device: {}", e))); }
        }
    });
}

/// New devices asking to be let in, looked for off the main thread.
pub fn look_for_joins(w: With) {
    background("cloud-e2ee-joins", move || { let api = w.api(); let _ = w.tx.send(Event::E2ee(News::Joins(joins(&w.home, &api)))); });
}
