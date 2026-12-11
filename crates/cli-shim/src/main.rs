//! `quiet.exe`: starts `quiet_md.exe --cli` beside it, which inherits this
//! console's input and output, and passes its exit code on. packaging copies
//! this as quiet.exe (scripts/package-windows.ps1).

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let Some(app) = std::env::current_exe().ok().and_then(|me| Some(me.parent()?.join(if cfg!(windows) { "quiet_md.exe" } else { "quiet_md" }))) else { return ExitCode::from(1) };
    let mut child = match Command::new(&app).arg("--cli").args(std::env::args_os().skip(1)).spawn() {
        Ok(c) => c,
        Err(e) => { eprintln!("quiet: can't start {}: {e}", app.display()); return ExitCode::from(1) }
    };
    #[cfg(windows)]
    tie(&child);
    match child.wait() { Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8), Err(_) => ExitCode::from(1) }
}

/// A GUI program isn't on the console, so Ctrl+C or closing the window ends only
/// this one: a job that kills what it holds when its last handle closes (this
/// process's, at exit) takes the app's copy along.
#[cfg(windows)]
fn tie(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() { return }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        AssignProcessToJobObject(job, child.as_raw_handle() as _);
        // `job` stays open until this process exits.
    }
}
