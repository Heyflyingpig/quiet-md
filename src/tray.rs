//! 系统托盘 (Windows, Linux): closing the last window leaves Quiet running behind an icon there,
//! cloud sync, the update check and the folders' watch going on; macOS keeps running after ⌘W anyway
//! (main.rs). A click on the icon brings the last window back (a new main window when none is
//! open); its menu has 打开 Quiet, 新建文档, 重启以更新 once a package is ready (update.rs) and
//! 退出 Quiet, which with Ctrl+Q is the only way out. 设置 › 通用's switch
//! (`close_to_tray`, on by default) puts the icon up or takes it down; the first time a window
//! closes into it a notice says where Quiet went, once.
//!
//! Windows: Shell_NotifyIcon on a hidden window of its own, on the main thread (whose message loop
//! is GPUI's); a restarted Explorer gets the icon back (`TaskbarCreated`). The installer's
//! CloseApplications reaches the process through GPUI's hidden top-level window (WM_ENDSESSION).
//! Linux: a StatusNotifierItem over D-Bus (ksni). Where no tray host answers (GNOME without the
//! AppIndicator extension), or it goes away, there is no icon and closing the last window quits,
//! leaving nothing unseen running.

#![cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]

use gpui::App;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd { Open, NewDoc, Update, Quit }

/// The icon is up.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// A downloaded version waits (`update_ready`): the menu offers 重启以更新.
static UPDATE: AtomicBool = AtomicBool::new(false);
/// Picked on the icon (from the tray's thread on Linux), for `init`'s loop, and its waker.
static PICKED: std::sync::Mutex<(Vec<Cmd>, Option<std::task::Waker>)> = std::sync::Mutex::new((Vec::new(), None));

/// Whether this system has a tray Quiet uses.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "linux"));

/// Closing the last window leaves Quiet running here (the icon is up and the switch on).
pub fn keeps_running() -> bool { SHOWN.load(Ordering::Acquire) && crate::settings::prefs().close_to_tray }

fn send(cmd: Cmd) {
    let Ok(mut p) = PICKED.lock() else { return };
    p.0.push(cmd);
    if let Some(w) = p.1.take() { w.wake() }
}

fn picked() -> impl std::future::Future<Output = Vec<Cmd>> {
    std::future::poll_fn(|cx| {
        let Ok(mut p) = PICKED.lock() else { return std::task::Poll::Pending };
        if p.0.is_empty() { p.1 = Some(cx.waker().clone()); std::task::Poll::Pending } else { std::task::Poll::Ready(std::mem::take(&mut p.0)) }
    })
}

/// Puts the icon up (when the switch is on) and carries out what is picked on it. Not in a script.
pub fn init(cx: &mut App) {
    if !SUPPORTED || crate::devtools::scripted() { return }
    cx.spawn(async |cx| loop {
        for cmd in picked().await { cx.update(|cx| handle(cmd, cx)); }
    }).detach();
    // Gone with the process, not left as a ghost until the pointer passes over it.
    cx.on_app_quit(|_| { take_down(); async {} }).detach();
    sync();
}

/// The icon follows 设置 › 通用's switch.
pub fn sync() {
    if !SUPPORTED || crate::devtools::scripted() { return }
    let want = crate::settings::prefs().close_to_tray;
    if want && !SHOWN.load(Ordering::Acquire) {
        let up = imp::add();
        crate::logging::write(if up { "tray: icon up" } else { "tray: no system tray; closing the last window quits" });
        SHOWN.store(up, Ordering::Release);
    } else if !want { take_down() }
}

fn take_down() {
    if SHOWN.swap(false, Ordering::AcqRel) { imp::remove() }
}

/// A downloaded version is ready, or no longer: the menu's 重启以更新.
pub fn update_ready(ready: bool) {
    if UPDATE.swap(ready, Ordering::AcqRel) != ready && SHOWN.load(Ordering::Acquire) { imp::refresh() }
}

/// The last window closed and Quiet stays: the first time, a notice says where it went.
pub fn left_running(cx: &mut App) {
    let mut p = crate::settings::prefs();
    if p.tray_hinted { return }
    p.tray_hinted = true;
    if let Err(e) = crate::settings::save(&p) { crate::logging::write(&format!("tray: {e}")) }
    use crate::settings::tr;
    notify(tr("Quiet 仍在后台运行", "Quiet is still running"), tr("可在系统托盘中找到。", "You can find it in the system tray."), cx);
}

/// A notice from the tray: Windows' balloon (a toast on Windows 10 and 11) from the icon, else the system's notification.
pub fn notify(title: &str, body: &str, cx: &mut App) {
    if SHOWN.load(Ordering::Acquire) && imp::notice(title, body) { return }
    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    cx.show_system_notification(gpui::SystemNotification { tag: "quiet-tray".into(), title: title.to_string().into(), body: body.to_string().into(), actions: vec![] });
    let _ = cx;
}

fn handle(cmd: Cmd, cx: &mut App) {
    match cmd {
        Cmd::Open => crate::local_files::show_app(cx),
        Cmd::NewDoc => {
            crate::local_files::show_app(cx);
            // Once the window has listed its folders: a document needs one to go in.
            cx.spawn(async |cx| {
                for _ in 0..200 {
                    let done = cx.update(|cx| {
                        let Some(w) = crate::local_files::front_window(cx) else { return true };
                        w.update(cx, |ws, window, cx| { if ws.starting() { return false } ws.new_doc(window, cx); true }).unwrap_or(true)
                    });
                    if done { return }
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                }
            }).detach();
        }
        Cmd::Update => crate::update::install(cx),
        Cmd::Quit => crate::app::quit(cx),
    }
}

/// The menu's items, in order: (command, label). 重启以更新 only while a package waits.
fn items() -> Vec<(Cmd, &'static str)> {
    use crate::settings::tr;
    let mut v = vec![(Cmd::Open, tr("打开 Quiet", "Open Quiet")), (Cmd::NewDoc, tr("新建文档", "New Document"))];
    if UPDATE.load(Ordering::Acquire) { v.push((Cmd::Update, tr("重启以更新", "Restart to Update"))) }
    v.push((Cmd::Quit, tr("退出 Quiet", "Quit Quiet")));
    v
}

#[cfg(windows)]
mod imp {
    use super::{Cmd, items, send};
    use std::cell::Cell;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::{LIM_LARGE, LIM_SMALL, LoadIconMetric};
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{PCWSTR, w};

    const WM_TRAY: u32 = WM_APP + 0x51;
    /// NIN_SELECT and NIN_KEYSELECT (a click, Enter or Space on the icon).
    const SELECT: u32 = WM_USER;
    const KEYSELECT: u32 = WM_USER + 1;
    const ID: u32 = 1;
    thread_local! {
        static WINDOW: Cell<isize> = const { Cell::new(0) };
        static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    }

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
    fn fill(to: &mut [u16], s: &str) { let n = to.len() - 1; for (d, c) in to.iter_mut().zip(s.encode_utf16().take(n).chain([0])) { *d = c } }
    fn instance() -> HINSTANCE { unsafe { GetModuleHandleW(None).map(Into::into).unwrap_or_default() } }
    /// The app icon (the exe's resource 1) at the size the system wants.
    fn icon(size: windows::Win32::UI::Controls::_LI_METRIC) -> HICON { unsafe { LoadIconMetric(Some(instance()), PCWSTR(1 as _), size).unwrap_or_default() } }
    fn data(hwnd: HWND) -> NOTIFYICONDATAW { NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: ID, ..Default::default() } }

    pub fn add() -> bool {
        unsafe {
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance(), lpszClassName: w!("QuietTray"), ..Default::default() };
            RegisterClassW(&class);
            TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            let hwnd = match CreateWindowExW(WS_EX_TOOLWINDOW, w!("QuietTray"), w!("Quiet"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(instance()), None) {
                Ok(h) => h,
                Err(e) => { crate::logging::write(&format!("tray: window: {e}")); return false }
            };
            WINDOW.set(hwnd.0 as isize);
            if put(hwnd) { return true }
            let _ = DestroyWindow(hwnd);
            WINDOW.set(0);
            false
        }
    }

    fn put(hwnd: HWND) -> bool {
        let mut d = data(hwnd);
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = icon(LIM_SMALL);
        fill(&mut d.szTip, "Quiet");
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &d).as_bool() { crate::logging::write(&format!("tray: NIM_ADD: {}", windows::core::Error::from_win32())); return false }
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
        }
        true
    }

    pub fn remove() {
        let hwnd = HWND(WINDOW.replace(0) as _);
        if hwnd.0.is_null() { return }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
            let _ = DestroyWindow(hwnd);
        }
    }

    /// The menu is made each time it opens.
    pub fn refresh() {}

    pub fn notice(title: &str, body: &str) -> bool {
        let hwnd = HWND(WINDOW.get() as _);
        if hwnd.0.is_null() { return false }
        let mut d = data(hwnd);
        d.uFlags = NIF_INFO;
        fill(&mut d.szInfoTitle, title);
        fill(&mut d.szInfo, body);
        d.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        d.hBalloonIcon = icon(LIM_LARGE);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() }
    }

    fn menu(hwnd: HWND, x: i32, y: i32) {
        let items = items();
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let labels: Vec<Vec<u16>> = items.iter().map(|(_, l)| wide(l)).collect();
            for (i, ((cmd, _), label)) in items.iter().zip(&labels).enumerate() {
                if *cmd == Cmd::Quit { let _ = AppendMenuW(m, MF_SEPARATOR, 0, None); }
                let _ = AppendMenuW(m, MF_STRING, i + 1, PCWSTR(label.as_ptr()));
            }
            let _ = SetMenuDefaultItem(m, 1, 0);
            // Without it the menu stays open when clicked away from.
            let _ = SetForegroundWindow(hwnd);
            let picked = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0, x, y, hwnd, None).0;
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(m);
            if let Some((cmd, _)) = (picked as usize).checked_sub(1).and_then(|i| items.get(i)) { send(*cmd) }
        }
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_TRAY {
            // NOTIFYICON_VERSION_4: the event in lparam's low word, where the pointer is in wparam's.
            match (lparam.0 & 0xffff) as u32 {
                SELECT | KEYSELECT | WM_LBUTTONDBLCLK => send(Cmd::Open),
                WM_CONTEXTMENU => menu(hwnd, (wparam.0 & 0xffff) as i16 as i32, ((wparam.0 >> 16) & 0xffff) as i16 as i32),
                _ => {}
            }
            return LRESULT(0)
        }
        // Explorer restarted: the icons it showed are gone.
        if msg != 0 && msg == TASKBAR_CREATED.get() { put(hwnd); return LRESULT(0) }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Cmd, items, send};
    use ksni::blocking::TrayMethods;

    struct Tray;
    static HANDLE: std::sync::Mutex<Option<ksni::blocking::Handle<Tray>>> = std::sync::Mutex::new(None);

    /// The app icon, ARGB32 in network order, at the sizes panels draw it.
    fn icons() -> Vec<ksni::Icon> {
        static ICONS: std::sync::OnceLock<Vec<ksni::Icon>> = std::sync::OnceLock::new();
        ICONS.get_or_init(|| {
            let Ok(img) = image::load_from_memory_with_format(include_bytes!("../assets/branding/app-icon-352.png"), image::ImageFormat::Png) else { return vec![] };
            [22u32, 32, 48, 64].into_iter().map(|n| {
                let rgba = img.resize_exact(n, n, image::imageops::FilterType::Lanczos3).to_rgba8();
                ksni::Icon { width: n as i32, height: n as i32, data: rgba.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect() }
            }).collect()
        }).clone()
    }

    impl ksni::Tray for Tray {
        fn id(&self) -> String { "quiet-md".into() }
        fn title(&self) -> String { "Quiet".into() }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> { icons() }
        fn tool_tip(&self) -> ksni::ToolTip { ksni::ToolTip { title: "Quiet".into(), ..Default::default() } }
        fn activate(&mut self, _x: i32, _y: i32) { send(Cmd::Open) }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            let mut v = vec![];
            for (cmd, label) in items() {
                if cmd == Cmd::Quit { v.push(ksni::MenuItem::Separator) }
                v.push(ksni::menu::StandardItem { label: label.into(), activate: Box::new(move |_: &mut Self| send(cmd)), ..Default::default() }.into());
            }
            v
        }
        // The panel's tray went away: no icon now, so closing the last window quits.
        fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
            super::SHOWN.store(false, std::sync::atomic::Ordering::Release);
            false
        }
    }

    pub fn add() -> bool {
        match Tray.spawn() {
            Ok(h) => { if let Ok(mut s) = HANDLE.lock() { *s = Some(h) } true }
            Err(e) => { crate::logging::write(&format!("tray: {e}")); false }
        }
    }

    pub fn remove() {
        if let Some(h) = HANDLE.lock().ok().and_then(|mut s| s.take()) { let _ = h.shutdown(); }
    }

    pub fn refresh() {
        if let Ok(s) = HANDLE.lock() && let Some(h) = &*s { h.update(|_| {}); }
    }

    /// The system's notification does it.
    pub fn notice(_title: &str, _body: &str) -> bool { false }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub fn add() -> bool { false }
    pub fn remove() {}
    pub fn refresh() {}
    pub fn notice(_title: &str, _body: &str) -> bool { false }
}
