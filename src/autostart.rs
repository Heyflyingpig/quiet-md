//! 设置 › 通用's 登录时启动 Quiet (#486): the system starts Quiet when the person logs in, quietly —
//! no window, only the tray icon (Windows, Linux) or the Dock (macOS); a click there opens it.
//! The system holds the answer, not the preferences (it can be switched off there too):
//! macOS's login items (SMAppService, macOS 13 on), Windows' Run key, Linux's XDG autostart entry.
//! Windows and Linux start it with `--background`; macOS says so in its launch event.

#![cfg_attr(not(any(target_os = "macos", windows, target_os = "linux")), allow(dead_code))]

/// The argument the Run key and the autostart entry start Quiet with.
pub const BACKGROUND: &str = "--background";

/// Whether this system has login items Quiet can join: a desktop, macOS from 13.
pub fn supported() -> bool { imp::supported() }

/// What the system said last: read once a run (the settings page draws often), then what `set` made it.
static ON: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

/// Whether the system starts Quiet at login.
pub fn enabled() -> bool {
    use std::sync::atomic::Ordering;
    match ON.load(Ordering::Relaxed) { 2 => { let on = imp::enabled(); ON.store(on as u8, Ordering::Relaxed); on } v => v == 1 }
}

/// Start Quiet at login, or no longer.
pub fn set(on: bool) -> Result<(), String> {
    let r = imp::set(on);
    ON.store(2, std::sync::atomic::Ordering::Relaxed);
    r
}

/// Whether the system started this run at login: open no window then.
pub fn at_login() -> bool {
    static AT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AT.get_or_init(|| std::env::args().skip(1).any(|a| a == BACKGROUND) || imp::launched_as_login_item())
}

#[cfg(target_os = "macos")]
mod imp {
    use objc::runtime::{Class, Object};
    use objc::{msg_send, sel, sel_impl};

    #[link(name = "ServiceManagement", kind = "framework")]
    unsafe extern "C" {}

    fn service() -> Option<*mut Object> {
        let class = Class::get("SMAppService")?;
        let s: *mut Object = unsafe { msg_send![class, mainAppService] };
        (!s.is_null()).then_some(s)
    }

    pub fn supported() -> bool { service().is_some() }

    /// SMAppServiceStatus: 1 enabled; 2 requires approval (switched off in System Settings › Login Items,
    /// which shows it there to switch on again) counts as asked for.
    pub fn enabled() -> bool { service().is_some_and(|s| { let st: isize = unsafe { msg_send![s, status] }; matches!(st, 1 | 2) }) }

    pub fn set(on: bool) -> Result<(), String> {
        let s = service().ok_or("SMAppService")?;
        let mut err: *mut Object = std::ptr::null_mut();
        let ok: bool = unsafe { if on { msg_send![s, registerAndReturnError: &mut err] } else { msg_send![s, unregisterAndReturnError: &mut err] } };
        if ok || err.is_null() { return Ok(()) }
        let desc: *mut Object = unsafe { msg_send![err, localizedDescription] };
        let utf8: *const std::ffi::c_char = unsafe { msg_send![desc, UTF8String] };
        Err(if utf8.is_null() { "SMAppService".into() } else { unsafe { std::ffi::CStr::from_ptr(utf8) }.to_string_lossy().into_owned() })
    }

    /// The open-application Apple event that launched this run carries keyAELaunchedAsLogInItem
    /// ('lgit') as its property: read while the app finishes launching.
    pub fn launched_as_login_item() -> bool {
        const OPEN_APPLICATION: u32 = u32::from_be_bytes(*b"oapp");
        const PROP_DATA: u32 = u32::from_be_bytes(*b"prdt");
        const LOGIN_ITEM: u32 = u32::from_be_bytes(*b"lgit");
        let Some(class) = Class::get("NSAppleEventManager") else { return false };
        unsafe {
            let m: *mut Object = msg_send![class, sharedAppleEventManager];
            let ev: *mut Object = msg_send![m, currentAppleEvent];
            if ev.is_null() { return false }
            let id: u32 = msg_send![ev, eventID];
            if id != OPEN_APPLICATION { return false }
            let p: *mut Object = msg_send![ev, paramDescriptorForKeyword: PROP_DATA];
            if p.is_null() { return false }
            let code: u32 = msg_send![p, enumCodeValue];
            code == LOGIN_ITEM
        }
    }
}

#[cfg(windows)]
mod imp {
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Quiet";

    fn command() -> Option<String> { Some(format!("\"{}\" {}", std::env::current_exe().ok()?.display(), super::BACKGROUND)) }

    pub fn supported() -> bool { true }

    /// Ours, and pointing at this copy (a portable one moved, or another install, is not).
    pub fn enabled() -> bool {
        windows_registry::CURRENT_USER.open(RUN).and_then(|k| k.get_string(NAME)).ok().zip(command()).is_some_and(|(v, c)| v.eq_ignore_ascii_case(&c))
    }

    pub fn set(on: bool) -> Result<(), String> {
        let key = windows_registry::CURRENT_USER.create(RUN).map_err(|e| e.to_string())?;
        if on { key.set_string(NAME, command().ok_or("current_exe")?).map_err(|e| e.to_string()) }
        else { match key.remove_value(NAME) { Ok(()) => Ok(()), Err(_) if key.get_string(NAME).is_err() => Ok(()), Err(e) => Err(e.to_string()) } }
    }

    pub fn launched_as_login_item() -> bool { false }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::PathBuf;

    fn entry() -> Option<PathBuf> { Some(dirs::config_dir()?.join("autostart").join("com.s1dashu.quietmd.desktop")) }

    /// The AppImage itself when run from one (its mount point changes each run), else this program.
    fn program() -> Option<PathBuf> { std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok()) }

    pub fn supported() -> bool { entry().is_some() }

    /// An entry there not switched off (`Hidden=true`, as desktops do).
    pub fn enabled() -> bool {
        entry().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|s| !s.lines().any(|l| l.trim() == "Hidden=true"))
    }

    pub fn set(on: bool) -> Result<(), String> {
        let path = entry().ok_or("XDG_CONFIG_HOME")?;
        if !on { return match std::fs::remove_file(&path) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()), _ => Ok(()) } }
        let exe = program().ok_or("current_exe")?;
        // Exec quotes the path (the desktop entry spec: `"`, `` ` ``, `$` and `\` escaped inside).
        let quoted: String = exe.to_string_lossy().chars().flat_map(|c| if matches!(c, '"' | '`' | '$' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
        let text = format!("[Desktop Entry]\nType=Application\nName=Quiet\nExec=\"{quoted}\" {}\nIcon=com.s1dashu.quietmd\nTerminal=false\nX-GNOME-Autostart-enabled=true\n", super::BACKGROUND);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())
    }

    pub fn launched_as_login_item() -> bool { false }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod imp {
    pub fn supported() -> bool { false }
    pub fn enabled() -> bool { false }
    pub fn set(_: bool) -> Result<(), String> { Err("unsupported".into()) }
    pub fn launched_as_login_item() -> bool { false }
}
