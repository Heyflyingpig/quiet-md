//! Android (docs/design/android.md): the app is a shared library that `QuietActivity`
//! (packaging/android) loads; the Activity owns the run loop and calls in through JNI
//! (vendor/gpui_android). `start` comes once, with the first surface: the app's own
//! directories become HOME and TMPDIR (so `dirs`, the library, settings and the sync
//! state all land in app-private storage), the session store becomes the Android
//! Keystore's, then the same `main` as everywhere else runs, its window drawn on that
//! surface.

use jni::{JNIEnv, JavaVM};
use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// The Activity, for calls into QuietActivity from any thread.
static HOST: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

/// Called by `GpuiActivity` with its first surface; 1 when the app started. On Android this is the
/// process's entry point, and `main` (which never runs on its own here) is called once from it.
#[unsafe(no_mangle)]
#[allow(clippy::main_recursion)]
pub extern "system" fn Java_org_holool_gpui_GpuiNative_start(mut env: JNIEnv, _: JClass, activity: JObject, surface: JObject, width: i32, height: i32, scale: f32) -> u8 {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> anyhow::Result<()> {
        if let (Ok(vm), Ok(a)) = (env.get_java_vm(), env.new_global_ref(&activity)) { let _ = HOST.set((vm, a)); }
        // Before anything reads the environment.
        if let Some(home) = dir(&mut env, &activity, "getFilesDir") { unsafe { std::env::set_var("HOME", &home) } }
        if let Some(tmp) = dir(&mut env, &activity, "getCacheDir") { unsafe { std::env::set_var("TMPDIR", &tmp) } }
        documents(&mut env, &activity);
        for (k, v) in env_extras(&mut env, &activity) { unsafe { std::env::set_var(k, v) } }
        keystore(&mut env, &activity);
        fdl_core::remote::cloud::local::set_escrow(Box::new(BlockStore::default()));
        if let Some(m) = string(&mut env, &activity, "deviceName") { fdl_core::store::set_device_name(&m) }
        gpui_android::initialize(&mut env, activity, surface, width, height, scale)?;
        crate::main();
        Ok(())
    }));
    match r {
        Ok(Ok(())) => 1,
        Ok(Err(e)) => { crate::logging::write(&format!("android start failed: {e:#}")); 0 }
        Err(_) => 0,
    }
}

/// Where the top-level folders live (QuietActivity.documentsDir: the app's own `Documents`,
/// LibraryPlace.kt) becomes the Documents folder every
/// part of the app asks `dirs::document_dir` for: the XDG pointer `dirs` reads on Android, in HOME.
fn documents(env: &mut JNIEnv, activity: &JObject) {
    let (Some(docs), Some(home)) = (string(env, activity, "documentsDir"), std::env::var_os("HOME")) else { return };
    let config = PathBuf::from(home).join(".config");
    let _ = std::fs::create_dir_all(&config);
    let line = format!("XDG_DOCUMENTS_DIR=\"{}\"\n", docs.replace('\\', "\\\\").replace('"', "\\\""));
    if std::fs::read_to_string(config.join("user-dirs.dirs")).ok().as_deref() != Some(&line) { let _ = std::fs::write(config.join("user-dirs.dirs"), line); }
    *DOCUMENTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(PathBuf::from(docs));
}

static DOCUMENTS: Mutex<Option<PathBuf>> = Mutex::new(None);

/// `path` as someone finds it on the phone: 「文件」 › Quiet › … for the app's own storage,
/// 内部存储 › Documents › Quiet › … for the shared folder; None for a path elsewhere.
pub fn shown(path: &std::path::Path) -> Option<String> {
    use crate::settings::tr;
    let docs = DOCUMENTS.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    let rest = path.strip_prefix(&docs).ok()?;
    let start = if docs.starts_with("/storage/") || docs.starts_with("/sdcard") { tr("内部存储 › Documents › Quiet", "Internal storage › Documents › Quiet") } else { tr("「文件」› Quiet", "Files › Quiet") };
    Some(rest.components().fold(start.to_string(), |s, c| format!("{s} › {}", c.as_os_str().to_string_lossy())))
}

/// `activity.<method>()` (a `java.io.File`) as a path.
fn dir(env: &mut JNIEnv, activity: &JObject, method: &str) -> Option<PathBuf> {
    let f = env.call_method(activity, method, "()Ljava/io/File;", &[]).and_then(|v| v.l()).ok()?;
    let p = env.call_method(&f, "getAbsolutePath", "()Ljava/lang/String;", &[]).and_then(|v| v.l()).ok()?;
    let p: String = env.get_string(&JString::from(p)).ok()?.into();
    Some(PathBuf::from(p))
}

/// `activity.<method>()` returning a String; None (and the exception cleared) if it failed.
pub(crate) fn string(env: &mut JNIEnv, activity: &JObject, method: &str) -> Option<String> {
    let v = match env.call_method(activity, method, "()Ljava/lang/String;", &[]).and_then(|v| v.l()) {
        Ok(v) => v,
        Err(_) => { let _ = env.exception_clear(); return None }
    };
    if v.is_null() { return None }
    env.get_string(&JString::from(v)).ok().map(Into::into)
}

/// Variables a debug build's launcher passed in the intent's `env` extras (`KEY=value`
/// lines): `QUIET_CLOUD_API` and the staging test sign-in for automated runs. Release
/// builds ignore them (QuietActivity reads them only when debuggable).
fn env_extras(env: &mut JNIEnv, activity: &JObject) -> Vec<(String, String)> {
    string(env, activity, "launchEnv").unwrap_or_default().lines()
        .filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.to_string()))
        .filter(|(k, _)| k.starts_with("QUIET_")).collect()
}

/// The cloud session goes in the Android Keystore (SharedPreferences encrypted with a key
/// that never leaves it); without it, the core falls back to a file only this app can read.
fn keystore(env: &mut JNIEnv, activity: &JObject) {
    let Ok(ctx) = env.call_method(activity, "getApplicationContext", "()Landroid/content/Context;", &[]).and_then(|v| v.l()) else { let _ = env.exception_clear(); return };
    let store = android_native_keyring_store::AndroidContext::new(env, &ctx).map_err(|e| e.to_string())
        .and_then(|c| android_native_keyring_store::Store::new_with_context(c, Default::default()).map_err(|e| e.to_string()));
    match store {
        Ok(s) => keyring_core::set_default_store(s),
        Err(e) => crate::logging::write(&format!("android keystore unavailable: {e}")),
    }
}

/// End-to-end encryption's escrow key in Google's Block Store (QuietActivity.escrowGet / escrowPut /
/// escrowAvailable, BlockStore.kt), the core's [`fdl_core::remote::cloud::local::Escrow`]: a new phone on the
/// same Google account unlocks with nothing asked (cloud-e2ee.md §6.2). Only where Block Store's cloud copy is
/// end-to-end encrypted (a screen lock). What was read or written is remembered: the settings page asks whether it is there.
#[derive(Default)]
struct BlockStore { seen: Mutex<std::collections::HashMap<(String, String), String>> }

impl fdl_core::remote::cloud::local::Escrow for BlockStore {
    fn get(&self, service: &str, account: &str) -> Option<String> {
        let k = (service.to_string(), account.to_string());
        if let Some(t) = self.seen.lock().unwrap_or_else(|e| e.into_inner()).get(&k) { return Some(t.clone()) }
        let t = with_activity(|env, a| {
            let (s, u) = (env.new_string(service)?, env.new_string(account)?);
            let v = env.call_method(a, "escrowGet", "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(&s), JValue::Object(&u)])?.l()?;
            if v.is_null() { return Ok(None) }
            Ok(Some(String::from(env.get_string(&JString::from(v))?)))
        }).flatten().filter(|t| !t.is_empty())?;
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).insert(k, t.clone());
        Some(t)
    }
    fn put(&self, service: &str, account: &str, text: &str) -> bool {
        let ok = with_activity(|env, a| {
            let (s, u, t) = (env.new_string(service)?, env.new_string(account)?, env.new_string(text)?);
            env.call_method(a, "escrowPut", "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z", &[JValue::Object(&s), JValue::Object(&u), JValue::Object(&t)])?.z()
        }).unwrap_or(false);
        if ok { self.seen.lock().unwrap_or_else(|e| e.into_inner()).insert((service.into(), account.into()), text.into()); }
        ok
    }
    fn available(&self) -> bool { with_activity(|env, a| env.call_method(a, "escrowAvailable", "()Z", &[])?.z()).unwrap_or(false) }
}

/// The system's Back (the button, or the swipe in from either side): what Esc would close goes
/// first (a menu, a picker, a dialog; Radix's order), then a phone's drawer, then the page goes back a level (the
/// phone's 「‹」), and at the top level the app goes to the background as Android's own apps do
/// (QuietActivity keeps it, it isn't closed). The Activity hides an open keyboard before this.
pub(crate) fn install_back() {
    gpui_android::on_back(|cx| {
        let Some(h) = cx.windows().into_iter().find_map(|w| w.downcast::<crate::app::Workspace>()) else { return false };
        let Ok(ws) = h.entity(cx) else { return false };
        // The editor's own menus and selections first; then, the editor out of the way (it spends Esc
        // on selecting its block, which Back is not), what Esc closes in the window.
        let closed = gpui::AppContext::update_window(cx, h.into(), |_, window, cx| {
            let editor = ws.read(cx).editor.clone();
            if let Some(e) = editor {
                if e.update(cx, |e, cx| e.back(window, cx)) { return true }
                if e.read(cx).focus.is_focused(window) { window.blur(cx); }
            }
            gpui::Keystroke::parse("escape").is_ok_and(|k| window.dispatch_keystroke(k, cx))
        }).unwrap_or(false);
        closed || h.update(cx, |w, window, cx| {
            // A phone's drawer closes before the page goes back.
            if w.sidebar_open && w.drawer(window) { w.sidebar_open = false; cx.notify(); return true }
            // 设置 and 回收站 aren't places on the page stack: 返回 as their own ← does (回收站 to 设置's
            // list when opened from it, a page of 设置 to the list, the list to where it was opened from).
            if matches!(w.view, crate::app::View::Settings | crate::app::View::Trash) { w.close_settings(cx); return true }
            if w.back_target().is_none() { return false }
            w.go_back(window, cx);
            true
        }).unwrap_or(false)
    });
}

/// Runs `f` with this thread's JNI env and the Activity (any thread; app classes are reached
/// through the Activity, since a native thread's class loader can't find them). None before
/// `start`, or when `f` threw.
pub(crate) fn with_activity<T>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let (vm, activity) = HOST.get()?;
    let mut env = vm.attach_current_thread().ok()?;
    match f(&mut env, activity.as_obj()) {
        Ok(v) => Some(v),
        Err(_) => { let _ = env.exception_clear(); None }
    }
}

/// Calls `QuietActivity.<method>` (a void method) from any thread.
fn call(method: &str, sig: &str, args: &[JValue]) -> bool {
    let Some((vm, activity)) = HOST.get() else { return false };
    let Ok(mut env) = vm.attach_current_thread() else { return false };
    if env.call_method(activity.as_obj(), method, sig, args).is_err() { let _ = env.exception_clear(); return false }
    true
}

/// Sign in with Google's answer, from the account sheet (QuietActivity.googleSignIn).
static GOOGLE: Mutex<Option<Result<String, String>>> = Mutex::new(None);

/// Opens the system's Google account sheet (Credential Manager); the id token, or why not
/// (`cancelled`, `unavailable`: no Google Play services or account provider), comes as
/// [`take_google`].
pub fn google_sign_in(nonce: &str) -> bool {
    *GOOGLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let Some((vm, _)) = HOST.get() else { return false };
    let Ok(env) = vm.attach_current_thread() else { return false };
    let Ok(n) = env.new_string(nonce) else { return false };
    call("googleSignIn", "(Ljava/lang/String;)V", &[JValue::Object(&n)])
}

/// The Home Screen's long-press items (`home_shortcuts`): type and title, one item per two lines.
pub fn set_home_shortcuts(items: &str) -> bool {
    let Some((vm, _)) = HOST.get() else { return false };
    let Ok(env) = vm.attach_current_thread() else { return false };
    let Ok(s) = env.new_string(items) else { return false };
    call("setHomeShortcuts", "(Ljava/lang/String;)V", &[JValue::Object(&s)])
}

/// Opens `url` in the browser (GpuiActivity.openUrl), from any thread.
pub fn open_url(url: &str) {
    let Some((vm, _)) = HOST.get() else { return };
    let Ok(env) = vm.attach_current_thread() else { return };
    let Ok(u) = env.new_string(url) else { return };
    call("openUrl", "(Ljava/lang/String;)V", &[JValue::Object(&u)]);
}

/// 扫码 (QuietActivity.scanQr): Google's code scanner; a `quietmd://` code read comes back as a link.
pub fn scan_qr() -> bool {
    use crate::settings::tr;
    let Some((vm, _)) = HOST.get() else { return false };
    let Ok(env) = vm.attach_current_thread() else { return false };
    let (Ok(d), Ok(f)) = (env.new_string(tr("扫码功能正在下载，请稍后再试。", "The scanner is still downloading. Try again in a moment.")), env.new_string(tr("没能打开扫码，可以用系统相机扫另一台设备上的二维码。", "The scanner didn’t open. Scan the code on your other device with the system camera instead."))) else { return false };
    call("scanQr", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&d), JValue::Object(&f)])
}

pub fn cancel_google_sign_in() { call("cancelGoogleSignIn", "()V", &[]); }

pub fn take_google() -> Option<Result<String, String>> { GOOGLE.lock().unwrap_or_else(|e| e.into_inner()).take() }

/// Whether this device has Google Play services, which the account sheet needs; without them
/// (many phones sold in China) Google's page opens in the browser instead (the desktop's way).
pub fn has_play_services() -> bool {
    let Some((vm, activity)) = HOST.get() else { return false };
    let Ok(mut env) = vm.attach_current_thread() else { return false };
    match env.call_method(activity.as_obj(), "hasPlayServices", "()Z", &[]).and_then(|v| v.z()) {
        Ok(v) => v,
        Err(_) => { let _ = env.exception_clear(); false }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_s1dashu_quietmd_QuietNative_google(mut env: JNIEnv, _: JClass, token: JString, error: JString) {
    let text = |env: &mut JNIEnv, s: &JString| if s.is_null() { None } else { env.get_string(s).ok().map(String::from) };
    let r = match (text(&mut env, &token), text(&mut env, &error)) {
        (Some(t), _) if !t.is_empty() => Ok(t),
        (_, e) => Err(e.unwrap_or_else(|| "cancelled".into())),
    };
    *GOOGLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
}

/// The device is back on a network (QuietActivity's network callback): sync now, not at the next retry.
static ONLINE: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_s1dashu_quietmd_QuietNative_online(_: JNIEnv, _: JClass) { ONLINE.store(true, Ordering::Relaxed) }

pub fn take_online() -> bool { ONLINE.swap(false, Ordering::Relaxed) }
