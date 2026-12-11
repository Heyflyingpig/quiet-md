//! A log file installed before anything else starts, so a failed launch still
//! leaves a trace: the Windows build has no console for `eprintln!`. Paths stay
//! `PathBuf` end to end (wide APIs on Windows), never UTF-8 or ANSI strings.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static FILE: OnceLock<Mutex<File>> = OnceLock::new();
static OPENED: OnceLock<PathBuf> = OnceLock::new();

/// `~/Library/Logs/quiet.md` on macOS, `%LOCALAPPDATA%\quiet.md\logs` on
/// Windows; independent of where the program itself lives.
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("QUIET_MD_LOG_DIR") { return PathBuf::from(d) }
    #[cfg(target_os = "macos")]
    let base = dirs::home_dir().map(|h| h.join("Library").join("Logs").join("quiet.md"));
    #[cfg(not(target_os = "macos"))]
    let base = fdl_core::app_dirs::data_local().map(|d| d.join("quiet.md").join("logs"));
    base.unwrap_or_else(|| fdl_core::vfs::temp_dir().join("quiet.md-logs"))
}

/// The file actually written (the temp fallback included).
pub fn path() -> PathBuf { OPENED.get().cloned().unwrap_or_else(|| dir().join("quiet-md.log")) }

/// One line from a process that does not keep the log open (the update's helper on Windows,
/// writing while the new version has it open).
#[cfg(windows)]
pub fn append(line: &str) {
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path()) { let _ = writeln!(f, "[{secs}] {line}"); }
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool { m.level() <= log::Level::Warn || m.target().starts_with("quiet_md") }
    fn log(&self, r: &log::Record) {
        // fonts::resolves asks on purpose for a family no system has; GPUI's warning of it is noise.
        if self.enabled(r.metadata()) && !(r.level() == log::Level::Warn && r.args().to_string().contains(crate::fonts::NO_SUCH_FAMILY)) { write(&format!("{} {}: {}", r.level(), r.target(), r.args())); }
    }
    fn flush(&self) {}
}

/// Opens the log (trimmed when large), captures `log` records (GPUI's
/// included) and panics. Falls back to the temp directory when the usual one
/// cannot be created; never fails the launch.
pub fn init() {
    let open = |dir: PathBuf| -> std::io::Result<File> {
        std::fs::create_dir_all(&dir)?;
        let p = dir.join("quiet-md.log");
        let big = std::fs::metadata(&p).is_ok_and(|m| m.len() > 1 << 20);
        if big { let _ = std::fs::rename(&p, dir.join("quiet-md.old.log")); }
        let f = OpenOptions::new().create(true).append(true).open(&p)?;
        let _ = OPENED.set(p);
        Ok(f)
    };
    if let Ok(f) = open(dir()).or_else(|_| open(fdl_core::vfs::temp_dir().join("quiet.md-logs"))) { let _ = FILE.set(Mutex::new(f)); }
    let _ = log::set_logger(&Logger).map(|()| log::set_max_level(log::LevelFilter::Info));
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write(&format!("PANIC {info}\n{}\n{}", std::backtrace::Backtrace::force_capture(), frames()));
        default(info);
    }));
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    write(&format!("start Quiet {} ({exe})", env!("CARGO_PKG_VERSION")));
}

/// The panicking stack as raw return addresses and the binary's load address:
/// release builds carry no symbols, so the backtrace above reads as unknown
/// frames. Resolve with the debug info scripts/release.sh keeps, e.g.
/// `atos -o quiet_md.dSYM -l <base> <addresses>` on macOS.
fn frames() -> String {
    use std::ffi::c_void;
    #[cfg_attr(target_family = "wasm", allow(unused_mut))]
    let mut ips = [std::ptr::null_mut::<c_void>(); 64];
    #[cfg(unix)]
    let (n, base) = {
        #[repr(C)] struct DlInfo { fname: *const i8, fbase: *mut c_void, sname: *const i8, saddr: *mut c_void }
        unsafe extern "C" { fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32; }
        let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
        unsafe { dladdr(frames as *const c_void, &mut info) };
        (stack(&mut ips), info.fbase)
    };
    #[cfg(windows)]
    let (n, base) = {
        #[link(name = "kernel32")]
        unsafe extern "system" { fn RtlCaptureStackBackTrace(skip: u32, n: u32, buf: *mut *mut c_void, hash: *mut u32) -> u16; fn GetModuleHandleW(name: *const u16) -> *mut c_void; }
        (unsafe { RtlCaptureStackBackTrace(0, 64, ips.as_mut_ptr(), std::ptr::null_mut()) } as usize, unsafe { GetModuleHandleW(std::ptr::null()) })
    };
    #[cfg(target_family = "wasm")]
    let (n, base) = (0usize, std::ptr::null_mut::<c_void>());
    let ips: Vec<String> = ips[..n].iter().map(|p| format!("{p:?}")).collect();
    format!("base {base:?} {} frames: {}", std::env::consts::ARCH, ips.join(" "))
}

/// libc's `backtrace` (macOS, glibc).
#[cfg(all(unix, not(target_os = "android")))]
fn stack(ips: &mut [*mut std::ffi::c_void; 64]) -> usize {
    unsafe extern "C" { fn backtrace(buf: *mut *mut std::ffi::c_void, size: i32) -> i32; }
    unsafe { backtrace(ips.as_mut_ptr(), 64) }.max(0) as usize
}

/// Android's bionic has `backtrace` only from API 33: a library that names it doesn't load on
/// older phones at all (#663: 0.2.6 closed at once on Android 10). The unwinder the NDK links in.
#[cfg(target_os = "android")]
fn stack(ips: &mut [*mut std::ffi::c_void; 64]) -> usize {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn _Unwind_Backtrace(cb: extern "C" fn(*mut c_void, *mut c_void) -> i32, arg: *mut c_void) -> i32;
        fn _Unwind_GetIP(ctx: *mut c_void) -> usize;
    }
    struct Walk<'a> { ips: &'a mut [*mut c_void; 64], n: usize }
    extern "C" fn step(ctx: *mut c_void, arg: *mut c_void) -> i32 {
        let w = unsafe { &mut *(arg as *mut Walk) };
        if w.n == w.ips.len() { return 5 } // _URC_END_OF_STACK
        w.ips[w.n] = unsafe { _Unwind_GetIP(ctx) } as *mut c_void;
        w.n += 1;
        0
    }
    let mut w = Walk { ips, n: 0 };
    unsafe { _Unwind_Backtrace(step, &mut w as *mut Walk as *mut c_void) };
    w.n
}

/// One line to the log file and stderr.
pub fn write(line: &str) {
    eprintln!("{line}");
    let Some(f) = FILE.get() else { return };
    let Ok(mut f) = f.lock() else { return };
    let secs = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _ = writeln!(f, "[{secs}] {line}");
    let _ = f.flush();
}

/// A launch that cannot continue: logged, shown (Windows has no console),
/// exit code 1.
pub fn fatal(what: &str, err: &anyhow::Error) -> ! {
    write(&format!("ERROR {what}: {err:#} (log: {})", path().display()));
    #[cfg(target_os = "windows")]
    {
        let text = format!("{what}\n\n{err:#}\n\n日志 / Log: {}", path().display());
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        #[link(name = "user32")]
        unsafe extern "system" { fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32; }
        // MB_OK | MB_ICONERROR
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(&text).as_ptr(), wide("Quiet").as_ptr(), 0x10); }
    }
    std::process::exit(1)
}
